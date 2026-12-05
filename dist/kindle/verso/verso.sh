#!/bin/sh
# Verso launcher. Pauses the Kindle UI, runs Verso, and always brings the
# Kindle UI back afterwards, even if Verso crashes or is killed. It also
# switches in updates that Verso staged, and goes back to the previous
# version if a new one fails to start, with renames from the plan Verso staged, and starts Verso
# again when it asks (Restart to apply).
#
# Started from the Kindle library (documents/Verso.sh), KUAL
# (extensions/verso/menu.json), KPM (its launch.sh) or scripts/deploy.sh; each
# passes its name as $1, for the log. Installed at /mnt/us/verso/verso.sh.
#
# This is the Kindle part: scripts/stage.sh --launcher kindle adds the part
# every launcher shares (dist/launcher/shared.sh) where it says so below.
#
# For scripts/test-launcher.sh only: VERSO_STORAGE_ROOT replaces /mnt/us,
# VERSO_TMP replaces /tmp, VERSO_FB replaces /dev/fb0 (VERSO_FB_SYSFS its
# /sys/class/graphics folder), VERSO_LAUNCHER_BIN holds fake Kindle commands
# and counting file tools, and VERSO_PRETTYVERSION replaces
# /etc/prettyversion.txt (the firmware version); shared.sh lists its own.

export PATH="/usr/sbin:/usr/bin:/sbin:/bin:${PATH}"
if [ -n "${VERSO_LAUNCHER_BIN}" ]; then
    PATH="${VERSO_LAUNCHER_BIN}:${PATH}"
    # The Kindle's busybox runs its own applets before anything in PATH;
    # functions come first.
    for c in pidof killall mv rm cp mkdir sync; do
        if [ -x "${VERSO_LAUNCHER_BIN}/${c}" ]; then
            eval "${c}() { \"\${VERSO_LAUNCHER_BIN}/${c}\" \"\$@\"; }"
        fi
    done
fi

ROOT="${VERSO_STORAGE_ROOT:-/mnt/us}"
TMP="${VERSO_TMP:-/tmp}"
FB="${VERSO_FB:-/dev/fb0}"
FB_SYSFS="${VERSO_FB_SYSFS:-/sys/class/graphics/fb0}"
DEVICE=Kindle

# @include shared.sh

FB_DUMP="${TMP}/verso-fb.dump"
PRETTYVERSION="${VERSO_PRETTYVERSION:-/etc/prettyversion.txt}"
# Shrinks the title bar on old firmware (see the pause), run from a copy.
TITLE_BAR_TOOL="${TMP}/verso-titlebar-$$"
# The bar's real height while it's shrunk, so a launch after one that was
# killed (and never restored it) can still put it back. Under /tmp, as the
# bar goes back to normal at a reboot. Below TITLE_BAR_MIN px it's shrunk.
TITLE_BAR_MARKER="${TMP}/verso-title-bar-height"
TITLE_BAR_MIN=10

# Wi-Fi transfer (crates/verso/src/transfer/mod.rs has the same names).
TRANSFER_FIREWALL="${TMP}/verso-transfer-firewall"
TRANSFER_PORT=80
# Automatic Wi-Fi's launch state (crates/verso/src/platform/wifi/mod.rs).
WIFI_RESTORE="${TMP}/verso-wifi-restore"
# Amazon's screensaver modules Verso unloaded, one per line (see stop_drawing).
SCREENSAVER_MARKER="${TMP}/verso-screensaver-unloaded"

# /mnt/us is a FUSE filesystem: run from a copy in /tmp.
run_from_tmp "$@"

take_lock || exit 0
trap release_lock EXIT

# Only one Verso at a time, including a process from an older launcher.
if pidof verso >/dev/null 2>&1 || launcher_alive "$(cat "${PIDFILE}" 2>/dev/null)"; then
    log "Verso is already running"
    exit 0
fi
# Don't fight another app for the screen, and don't start while asleep:
# pausing and restoring the Kindle UI underneath them would mess up their state.
if pidof reader.lua >/dev/null 2>&1; then
    log "KOReader is running; close it before starting Verso"
    exit 1
fi
POWER_STATE="$(lipc-get-prop com.lab126.powerd state 2>/dev/null)"
if [ "${POWER_STATE}" != "active" ]; then
    log "the Kindle isn't awake (power state: ${POWER_STATE}); not starting"
    exit 1
fi
echo $$ >"${PIDFILE}"

rotate_log

AWESOME_STOPPED=no
STATUS_STOPPED=no
VOLUMD_STOPPED=no
PILLOW_DISABLED=no
TITLE_BAR_HEIGHT=""
VERSO_PID=""
WATCHER=""
export VERSO_SYSTEM_ACK="${TMP}/verso-system-$$"

# Only the launcher changes the UI's running state. Versions up to
# 0.1.0-beta.16 ask for Amazon's sleep screen with USR1 and take the display
# back with USR2; kept for a version this launcher goes back to. Acknowledge
# only after the handoff.
native_sleep() {
    if killall -CONT awesome 2>/dev/null; then
        echo native >"${VERSO_SYSTEM_ACK}"
        log "native sleep screen"
    fi
}
verso_wake() {
    if killall -STOP awesome 2>/dev/null; then
        echo verso >"${VERSO_SYSTEM_ACK}"
        log "display returned to Verso"
    fi
}

# Removes every copy of the two firewall rules that open port $1, in both
# variants (crates/verso/src/platform/firewall.rs adds them; older Kindles
# take -m state instead of -m conntrack).
close_port() {
    for rule in "INPUT -p tcp --dport $1 -m conntrack --ctstate NEW,ESTABLISHED -j ACCEPT" \
        "OUTPUT -p tcp --sport $1 -m conntrack --ctstate ESTABLISHED -j ACCEPT" \
        "INPUT -p tcp --dport $1 -m state --state NEW,ESTABLISHED -j ACCEPT" \
        "OUTPUT -p tcp --sport $1 -m state --state ESTABLISHED -j ACCEPT"; do
        n=0
        # shellcheck disable=SC2086 # the rule is split into words on purpose
        while [ "${n}" -lt 4 ] && iptables -D ${rule} 2>/dev/null; do
            n=$((n + 1))
        done
    done
}

# Turns Bluetooth back on after a switch to airplane mode. It goes down about
# a second after the switch, and a switch on sent before that is lost, so wait
# for it to read off; if it never does, ask anyway
# (crates/verso/src/platform/bluetooth.rs does the same).
restore_bluetooth() {
    n=0
    while [ "${n}" -lt 10 ] && [ "$(lipc-get-prop com.lab126.btfd BTstate 2>/dev/null)" = 1 ]; do
        sleep 1
        n=$((n + 1))
    done
    lipc-set-prop com.lab126.btfd BTenable 1:1
    log "turned Bluetooth back on after airplane mode"
}

# Automatic Wi-Fi switched Wi-Fi: put back the state Verso noted before its
# first switch ("wirelessEnable wifid", 0 or 1 each), in KOReader's order.
# A running SSH server (the "Keep SSH" exit, or one started outside Verso)
# needs Wi-Fi, so then nothing is turned off; turning it back on is fine.
restore_wifi() {
    [ -f "${WIFI_RESTORE}" ] || return 0
    wireless="" wifi=""
    read -r wireless wifi 2>/dev/null <"${WIFI_RESTORE}"
    rm -f "${WIFI_RESTORE}"
    case "${wireless}:${wifi}" in
        [01]:[01]) ;;
        *)
            log "not restoring Wi-Fi: unreadable launch state"
            return 0
            ;;
    esac
    if [ "${wireless}:${wifi}" != 1:1 ] &&
        { pidof dropbear >/dev/null 2>&1 || pidof sshd >/dev/null 2>&1; }; then
        log "an SSH server is running; leaving Wi-Fi as it is"
        return 0
    fi
    if [ "${wireless}" = 1 ]; then
        lipc-set-prop -i com.lab126.cmd wirelessEnable 1
        lipc-set-prop -i com.lab126.wifid enable "${wifi}"
    else
        # Switching to airplane mode takes Bluetooth down with it.
        bluetooth=0
        if [ "$(lipc-get-prop com.lab126.cmd wirelessEnable 2>/dev/null)" = 1 ]; then
            bluetooth="$(lipc-get-prop com.lab126.btfd BTstate 2>/dev/null)"
        fi
        lipc-set-prop -i com.lab126.wifid enable "${wifi}"
        lipc-set-prop -i com.lab126.cmd wirelessEnable 0
        [ "${bluetooth}" = 1 ] && restore_bluetooth
    fi
    log "restored Wi-Fi to its launch state (wirelessEnable ${wireless}, wifid ${wifi})"
}

restore() {
    # Nothing may interrupt this.
    trap '' INT TERM HUP USR1 USR2
    trap - EXIT
    [ -n "${WATCHER}" ] && kill "${WATCHER}" 2>/dev/null
    log "restoring the Kindle UI"
    resume_drawing
    # Put back what was on screen before, so there's no flash of our UI
    # while the home screen loads.
    if [ -f "${FB_DUMP}" ]; then
        cat "${FB_DUMP}" >"${FB}" 2>/dev/null
        rm -f "${FB_DUMP}"
    fi
    [ "${PILLOW_DISABLED}" = yes ] && lipc-set-prop com.lab126.pillow disableEnablePillow enable
    lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home
    # After awesome is back: it applies the change.
    if [ -n "${TITLE_BAR_HEIGHT}" ]; then
        if "${TITLE_BAR_TOOL}" restore "${TITLE_BAR_HEIGHT}" >>"${LOG}" 2>&1; then
            rm -f "${TITLE_BAR_MARKER}"
            log "restored the title bar"
        else
            log "couldn't restore the title bar to ${TITLE_BAR_HEIGHT} px; the next launch will try again"
        fi
    fi
    rm -f "${TITLE_BAR_TOOL}"
    if [ "$(cat "${PIDFILE}" 2>/dev/null)" = "$$" ]; then
        rm -f "${PIDFILE}"
    fi
    rm -f "${VERSO_SYSTEM_ACK}" "${HUNG}" "${RUNNING}" "${REOPEN}"
    # An update download keeps the Kindle awake and leaves this marker until
    # it turns that off again. If Verso died first, turn it off here.
    if [ -f "${AWAKE_MARKER}" ]; then
        lipc-set-prop com.lab126.powerd preventScreenSaver 0 && rm -f "${AWAKE_MARKER}"
        log "turned off keep-awake left by an update download"
    fi
    # Wi-Fi transfer opens port 80 while its screen is open, with a marker.
    # If Verso died first, close it. (It keeps the Kindle awake by restarting
    # the idle countdown, which needs no undoing.)
    if [ -f "${TRANSFER_FIREWALL}" ]; then
        close_port "${TRANSFER_PORT}"
        rm -f "${TRANSFER_FIREWALL}"
        log "closed port ${TRANSFER_PORT}, left open by Wi-Fi transfer"
    fi
    restore_wifi
    log "done"
    # Last: a pending USB insertion may unmount /mnt/us immediately. Finish
    # all app storage access before handing it back to volumd.
    [ "${VOLUMD_STOPPED}" = yes ] && killall -CONT volumd 2>/dev/null
    release_lock
}

# Stops the Kindle UI drawing over Verso (pillow is disabled separately).
# Each flag is set *before* acting, so an interruption can't skip its undo.
stop_drawing() {
    AWESOME_STOPPED=yes
    killall -STOP awesome 2>/dev/null || true  # window manager: stops the UI drawing over us
    STATUS_STOPPED=yes
    killall -STOP JunoStatusBarDriver 2>/dev/null || true  # the clock has its own process on PW6
    # Amazon's screensaver lives in blanket, not awesome, and repaints its
    # sleep screen (a book cover with Display cover on) over Verso's when the
    # Kindle hibernates, about an hour into sleep. Kindles with Special
    # Offers load ad_screensaver instead. The marker, in /tmp like the
    # modules' state, lets the next launch load them back if this one is
    # killed; it's appended to so a killed launcher's list isn't lost.
    loaded=" $(lipc-get-prop com.lab126.blanket load 2>/dev/null) "
    for module in screensaver ad_screensaver; do
        case "${loaded}" in
            *" ${module} "*)
                echo "${module}" >>"${SCREENSAVER_MARKER}"
                lipc-set-prop com.lab126.blanket unload "${module}" 2>>"${LOG}" || true
                ;;
        esac
    done
}

# Undoes Verso's framebuffer changes and lets the Kindle UI draw again.
resume_drawing() {
    if [ -f "${SCREENSAVER_MARKER}" ]; then
        for module in $(sort -u "${SCREENSAVER_MARKER}"); do
            lipc-set-prop com.lab126.blanket load "${module}" 2>>"${LOG}" || log "couldn't load Amazon's ${module} back"
        done
        rm -f "${SCREENSAVER_MARKER}"
    fi
    restore_framebuffer
    [ "${STATUS_STOPPED}" = yes ] && killall -CONT JunoStatusBarDriver 2>/dev/null
    STATUS_STOPPED=no
    [ "${AWESOME_STOPPED}" = yes ] && killall -CONT awesome 2>/dev/null
    AWESOME_STOPPED=no
}

# The Kindle asked for its passcode on wake (powerd's goingToPasswdDlg).
# Only the Kindle UI can show the PIN dialog, and powerd sends
# outOfScreenSaver only once it's entered, so Verso left (EXIT_PASSCODE).
# Lets the Kindle UI draw until the Kindle is unlocked, however long that
# takes (it sleeps and asks again as it does without Verso), then pauses it
# again. Not the whole restore: Home isn't started and the saved screen isn't
# put back. Called by run_loop.
unlock_with_device_ui() {
    log "passcode: showing the Kindle's PIN dialog"
    # Listening before the dialog can show, so the unlock can't be missed.
    # It prints only the event's arguments; 0 says the event came.
    lipc-wait-event com.lab126.powerd outOfScreenSaver >/dev/null 2>>"${LOG}" &
    WATCHER=$!
    resume_drawing
    [ "${PILLOW_DISABLED}" = yes ] && lipc-set-prop com.lab126.pillow disableEnablePillow enable
    PILLOW_DISABLED=no
    wait "${WATCHER}"
    unlocked=$?
    w="${WATCHER}"
    WATCHER=""
    if [ "${unlocked}" != 0 ]; then
        kill "${w}" 2>/dev/null || true
        log "passcode: lost track of the unlock (code ${unlocked}); leaving the Kindle UI on"
        return 1
    fi
    log "passcode: unlocked; starting Verso again"
    PILLOW_DISABLED=yes
    lipc-set-prop com.lab126.pillow disableEnablePillow disable
    stop_drawing
    return 0
}
trap restore EXIT
trap 'exit 1' INT TERM HUP
trap native_sleep USR1
trap verso_wake USR2

# The bytes from the framebuffer's start to the end of the visible screen:
# stride × (pan offset + yres). The virtual framebuffer is twice as tall, and
# 16.5 MiB at 32 bpp (Colorsoft). Empty when sysfs doesn't say.
fb_visible_bytes() {
    stride="$(cat "${FB_SYSFS}/stride" 2>/dev/null)"
    vsize="$(cat "${FB_SYSFS}/virtual_size" 2>/dev/null)"
    pan="$(cat "${FB_SYSFS}/pan" 2>/dev/null)"
    xres="${vsize%%,*}" yvirt="${vsize#*,}" pany="${pan#*,}"
    # modes lists the landscape mode too; the one as wide as the buffer counts.
    yres="$(sed -n "s/^U:${xres}x\([0-9]*\).*/\1/p" "${FB_SYSFS}/modes" 2>/dev/null | head -n 1)"
    case "${stride}:${xres}:${yvirt}" in *[!0-9:]* | :* | *::* | *:) return ;; esac
    case "${yres}" in '' | *[!0-9]*) yres="${yvirt}" ;; esac
    case "${pany}" in '' | *[!0-9]*) pany=0 ;; esac
    rows=$((pany + yres))
    [ "${rows}" -gt "${yvirt}" ] && rows="${yvirt}"
    echo $((stride * rows))
}

# Saves the screen for restore() to put back, so there's no flash of our UI
# while Home loads. Only if /tmp keeps FB_DUMP_MARGIN KiB free afterwards: /tmp
# is the 64 MiB /var tmpfs, and when it's full the mDNS responder can't write
# its files. Not dd: busybox head.
FB_DUMP_MARGIN=16384
save_screen() {
    bytes="$(fb_visible_bytes)"
    if [ -z "${bytes}" ]; then
        log "not saving the screen: the framebuffer's size is unknown"
        return
    fi
    free="$(df -Pk "${TMP}" 2>/dev/null | awk 'NR > 1 { a = $4 } END { print a }')"
    case "${free}" in '' | *[!0-9]*) free=0 ;; esac
    if [ $((free - (bytes + 1023) / 1024)) -lt "${FB_DUMP_MARGIN}" ]; then
        log "not saving the screen: ${free} KiB free in /tmp"
        return
    fi
    if ! head -c "${bytes}" "${FB}" >"${FB_DUMP}" 2>/dev/null; then
        rm -f "${FB_DUMP}"
        log "couldn't save the screen"
    fi
}

# Shows lines of text on the paused screen with Amazon's eips, for
# REFUSAL_WAIT seconds, when Verso can't. Lines of at most 28 characters,
# without apostrophes: eips_v2's font has none (it skips them), and its
# --wrap breaks words. An empty line leaves a gap.
show_message() {
    if command -v eips_v2 >/dev/null 2>&1; then
        # Firmware with eips_v2 can scale its font: 30 x 40 px at scale 5,
        # so 28 characters fit the narrowest such screen (1072 px).
        eips_v2 clear >/dev/null 2>&1
        y=160
        for line in "$@"; do
            [ -z "${line}" ] || eips_v2 text --scale 5 -x 60 -y "${y}" "${line}" >/dev/null 2>&1
            y=$((y + 64))
        done
    elif command -v eips >/dev/null 2>&1; then
        eips -c >/dev/null 2>&1
        row=4
        for line in "$@"; do
            [ -z "${line}" ] || eips 3 "${row}" "${line}" >/dev/null 2>&1
            row=$((row + 2))
        done
    else
        return 0
    fi
    sleep "${REFUSAL_WAIT}"
}

# The app Amazon's UI had in front. Its id only: nothing after it.
log_active_app() {
    app="$(lipc-get-prop com.lab126.appmgrd activeApp 2>/dev/null)"
    app="${app#app://}"
    log "active app at pause: ${app%%[!A-Za-z0-9._-]*}"
}

# What started us, for problem reports: only known names, so nothing else a
# caller passes ends up in the log. Older KPM packages pass nothing. $2 is how
# often documents/Verso.sh or KPM's launch.sh waited 0.1 s for the Home screen.
case "${2:-}" in
    '' | *[!0-9]*) WAITED="" ;;
    *) WAITED=" (waited $2 of 50 times for Home)" ;;
esac
case "${1:-}" in
    library | kual | kpm | deploy) log "launched from $1${WAITED}" ;;
    *) log "launched from an unknown source" ;;
esac
note_last_session
# Left by a passcode exit of a launch that was killed.
rm -f "${REOPEN}"
# A launcher that was killed left Wi-Fi as Automatic mode had it.
restore_wifi
# In the background: asking takes a moment, and the pause must not wait for it.
log_active_app &

# Pause the Kindle UI, the same way KOReader does on this firmware.
# Each flag is set *before* acting, so an interruption can't skip its undo.
log "pausing the Kindle UI"
save_screen
PILLOW_DISABLED=yes
lipc-set-prop com.lab126.pillow disableEnablePillow disable  # status bar
# Below 5.12.4 the framework draws the title bar's clock itself, every
# minute, paused awesome or not: shrink its window to 1 px, while awesome
# still runs to apply that. KOReader does the same, and not on 5.12.4 and
# later, where the Kindle UI could lock up on exit. From a copy in /tmp, so
# going back to a version without the tool can't strand the title bar.
FIRMWARE="$(sed -n 's/^Kindle \([0-9.]*\).*/\1/p' "${PRETTYVERSION}" 2>/dev/null |
    awk -F. 'NR == 1 { printf("%d%03d%03d\n", $1, $2, $3) }')"
if [ -n "${FIRMWARE}" ] && [ "${FIRMWARE}" -lt 5012004 ] && [ -x "${APP_DIR}/bin/verso-titlebar" ] &&
    cp -f "${APP_DIR}/bin/verso-titlebar" "${TITLE_BAR_TOOL}"; then
    TITLE_BAR_HEIGHT="$("${TITLE_BAR_TOOL}" shrink 2>>"${LOG}")"
    log "shrank the title bar from ${TITLE_BAR_HEIGHT:-an unknown height}"
    case "${TITLE_BAR_HEIGHT}" in
        '' | *[!0-9]*) TITLE_BAR_HEIGHT="" ;;
    esac
    if [ -n "${TITLE_BAR_HEIGHT}" ] && [ "${TITLE_BAR_HEIGHT}" -lt "${TITLE_BAR_MIN}" ]; then
        # Already shrunk by a launch that was killed before it restored the
        # bar: that isn't its height. Use the one noted then, else leave it.
        TITLE_BAR_HEIGHT="$(cat "${TITLE_BAR_MARKER}" 2>/dev/null)"
        case "${TITLE_BAR_HEIGHT}" in
            '' | *[!0-9]*) TITLE_BAR_HEIGHT="" ;;
        esac
        if [ -n "${TITLE_BAR_HEIGHT}" ] && [ "${TITLE_BAR_HEIGHT}" -ge "${TITLE_BAR_MIN}" ]; then
            log "the title bar was already shrunk; will restore it to ${TITLE_BAR_HEIGHT} px"
        else
            TITLE_BAR_HEIGHT=""
            log "the title bar was already shrunk and its height is unknown; not restoring it"
        fi
    elif [ -n "${TITLE_BAR_HEIGHT}" ]; then
        echo "${TITLE_BAR_HEIGHT}" >"${TITLE_BAR_MARKER}" 2>/dev/null
    fi
fi
stop_drawing
VOLUMD_STOPPED=yes
killall -STOP volumd 2>/dev/null  # USB: keeps /mnt/us mounted if a cable is plugged in

# Update files move only while USB can't take the storage away. Each launch
# tries to finish the job again; until one does, the files may be half one
# version and half the other, so Verso doesn't start, and the screen says why.
if ! prepare; then
    log "the files of an update are in an unfinished state; not starting Verso"
    save_report
    show_message "Verso could not finish" "switching versions, so it" "cannot start." "" \
        "Free some space or restart" "the Kindle and try again," "or install Verso again from" "its zip or KPM package."
    exit 1
fi

cd "${APP_DIR}" || exit 1
log_env
run_loop
exit "${RC}"