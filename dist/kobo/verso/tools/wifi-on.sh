#!/bin/sh
# Turns Wi-Fi on: powers the chip, loads the module, brings the interface
# up and starts wpa_supplicant, which joins the networks saved in Kobo's
# settings by itself, and a DHCP client that stays to follow the network.
# Verso runs it (platform/wifi/mod.rs). Ported from KOReader's
# platform/kobo/enable-wifi.sh and obtain-ip.sh (Copyright (C) the KOReader
# contributors, AGPL-3.0-or-later, https://github.com/koreader/koreader),
# under the same licence as Verso. Not ported: KOReader's closing of
# inherited files (Verso opens everything close-on-exec) and the CPU
# frequency switch for models older than Verso supports.
#
# Verso sets: WIFI_MODULE, PLATFORM and INTERFACE (from Nickel's
# environment, the interface fixed for the firmware line), WPA_CONF (Nickel's
# saved networks) and WPA_SYSLOG ("-s" on FW 4, whose wpa_supplicant logs to
# syslog), and VERSO, its binary, which powers the chip through ntx_io.
PATH="/sbin:/bin:/usr/sbin:/usr/bin:${PATH}"
VERSO="${VERSO:-$(dirname "$0")/../verso}"
: "${WIFI_MODULE:?}" "${PLATFORM:?}" "${INTERFACE:?}" "${WPA_CONF:?}"

# How each module is powered, which wpa_supplicant driver it takes and where
# its files are.
POWER_TOGGLE=module
WPA_DRIVER=wext
KMOD_PATH="/drivers/${PLATFORM}/wifi"
case "${WIFI_MODULE}" in
    moal)
        POWER_TOGGLE=ntx_io
        WPA_DRIVER=nl80211
        ;;
    wlan_drv_gen4m)
        POWER_TOGGLE=wmt
        WPA_DRIVER=nl80211
        KMOD_PATH="/drivers/${PLATFORM}/mt66xx"
        ;;
esac

loaded() {
    grep -q "^$1 " /proc/modules
}

# insmod_asneeded MODULE [PARAMS…]: loads the module unless it is.
insmod_asneeded() {
    kmod="$1"
    shift
    if ! loaded "${kmod}"; then
        insmod "${KMOD_PATH}/${kmod}.ko" "$@"
        usleep 250000
    fi
}

case "${POWER_TOGGLE}" in
    ntx_io)
        "${VERSO}" --wifi-chip on
        ;;
    wmt)
        # MediaTek loads its modules once and never unloads them. Nickel
        # starts the firmware daemons only the first time it turns Wi-Fi on
        # after a boot; loading the Wi-Fi modules without them reboots the
        # Kobo (koreader/koreader#16222). They need wmt_drv first.
        insmod_asneeded wmt_drv
        if ! pidof wmt_loader >/dev/null 2>&1 && [ -x /usr/bin/wmt_loader ]; then
            /usr/bin/wmt_loader </dev/null >/dev/null 2>&1 &
        fi
        if ! pidof wmt_launcher >/dev/null 2>&1; then
            /usr/bin/wmt_launcher -p /lib/firmware </dev/null >/dev/null 2>&1 &
            # Until it runs (unchecked how long it needs).
            n=0
            while ! pidof wmt_launcher >/dev/null 2>&1 && [ "${n}" -lt 20 ]; do
                usleep 100000
                n=$((n + 1))
            done
            sleep 1
        fi
        if ! pidof wmt_launcher >/dev/null 2>&1; then
            echo "wmt_launcher isn't running; not loading the Wi-Fi modules"
            exit 1
        fi
        insmod_asneeded wmt_chrdev_wifi
        insmod_asneeded wmt_cdev_bt
        insmod_asneeded "${WIFI_MODULE}"
        # From wmt_dbg_func_ctrl in MediaTek's wmt_dbg.c, as Nickel does it:
        # enable debug commands, the loopback test off, Nickel's ~1 s, the
        # loopback test on (blocks for ~1.3 s), then the chip on.
        echo "0xDB9DB9" >/proc/driver/wmt_dbg
        echo "7 9 0" >/proc/driver/wmt_dbg
        sleep 1
        echo "0xDB9DB9" >/proc/driver/wmt_dbg
        echo "7 9 1" >/proc/driver/wmt_dbg
        echo 1 >/dev/wmtWifi
        ;;
    *)
        if ! loaded sdio_wifi_pwr; then
            if [ -e "${KMOD_PATH}/sdio_wifi_pwr.ko" ]; then
                insmod "${KMOD_PATH}/sdio_wifi_pwr.ko"
            else
                # Models without the power module take an ioctl.
                "${VERSO}" --wifi-chip on
            fi
        fi
        ;;
esac
usleep 250000

if ! loaded "${WIFI_MODULE}"; then
    # The regulatory domain Nickel was set to, where the module takes one.
    COUNTRY_PARM=""
    KOBO_CONF="/mnt/onboard/.kobo/Kobo/Kobo eReader.conf"
    COUNTRY="$(grep "^WifiRegulatoryDomain=" "${KOBO_CONF}" 2>/dev/null | cut -d '=' -f2 | tr -d '\r')"
    # The file is on the user storage: only a country code goes on to insmod.
    case "${COUNTRY}" in [A-Za-z0-9][A-Za-z0-9]) ;; *) COUNTRY="" ;; esac
    if [ -n "${COUNTRY}" ]; then
        case "${WIFI_MODULE}" in
            8821cs) COUNTRY_PARM="rtw_country_code=${COUNTRY}" ;;
            moal) COUNTRY_PARM="reg_alpha2=${COUNTRY}" ;;
        esac
    fi
    VENDOR_PARM=""
    if [ "${WIFI_MODULE}" = moal ]; then
        # NXP's driver for the 88W8987 is told to be a client, and needs mlan.
        VENDOR_PARM="mod_para=nxp/wifi_mod_para_sd8987.conf"
        insmod "${KMOD_PATH}/mlan.ko"
        usleep 250000
    fi
    WIFI_PARM="${COUNTRY_PARM}${COUNTRY_PARM:+${VENDOR_PARM:+ }}${VENDOR_PARM}"
    if [ -e "${KMOD_PATH}/${WIFI_MODULE}.ko" ]; then
        # shellcheck disable=SC2086 # WIFI_PARM holds separate parameters
        insmod "${KMOD_PATH}/${WIFI_MODULE}.ko" ${WIFI_PARM}
    elif [ -e "/drivers/${PLATFORM}/${WIFI_MODULE}.ko" ]; then
        # shellcheck disable=SC2086
        insmod "/drivers/${PLATFORM}/${WIFI_MODULE}.ko" ${WIFI_PARM}
    fi
fi

# Racy: Nickel waits this long after loading the module, and so must we.
if [ "${WIFI_MODULE}" = moal ]; then
    sleep 2
else
    sleep 1
fi

ifconfig "${INTERFACE}" up
[ "${WIFI_MODULE}" = dhd ] && wlarm_le -i "${INTERFACE}" up

if ! pkill -0 wpa_supplicant; then
    # shellcheck disable=SC2086 # WPA_SYSLOG is a flag or nothing
    wpa_supplicant -D "${WPA_DRIVER}" ${WPA_SYSLOG} -i "${INTERFACE}" -c "${WPA_CONF}" \
        -C /var/run/wpa_supplicant -B </dev/null >/dev/null 2>&1
fi

# The DHCP client stays in the background: it gets a lease once
# wpa_supplicant has joined a network, and a new one after roaming.
# dhcpcd is what Nickel uses; udhcpc trips over current firmware
# (koreader/koreader#6421), so it is only the fallback.
if [ -x /sbin/dhcpcd ]; then
    pkill -0 dhcpcd || dhcpcd -b -t 0 "${INTERFACE}" </dev/null >/dev/null 2>&1
else
    hn="$(hostname -s)"
    [ "${hn}" = "(none)" ] && hn=kobo
    pkill -0 udhcpc || udhcpc -S -b -i "${INTERFACE}" -s /etc/udhcpc.d/default.script -x "hostname:${hn}" \
        </dev/null >/dev/null 2>&1
fi

[ -e "/sys/class/net/${INTERFACE}" ] || { echo "no ${INTERFACE} after loading ${WIFI_MODULE}"; exit 1; }
exit 0
