# Kindle Notes

Hardware, firmware and integration facts for running Verso on jailbroken
Kindles. Facts observed on our test device (Kindle Paperwhite 6, 12th gen 2024,
firmware 5.18.5.0.1, kernel `5.15.41-lab126`) are marked **(measured)**;
behaviour on other models is **(to verify)**.

---

## 1. Target ABI, firmware and models

- **Build target:** `armv7-unknown-linux-musleabihf`, static (`+crt-static`),
  `-C target-cpu=cortex-a9` (`.cargo/config.toml` and `crengine-sys`
  `-mcpu=cortex-a9`): no system libc or `ld.so`, so one binary runs on hard-
  and soft-float firmware. Cortex-A9 enables NEON/VFPv3-D32 without emitting
  VFPv4 or hardware integer division that i.MX6SLL models (PW4, Basic 3) lack.
  `scripts/stage.sh` checks the ELF.
- **Firmware:** 5.16.3+ (hard-float), plus older models on their last
  soft-float firmware, where KUAL is the launcher and KPM isn't built for them:
  PW3, Basic 2, Oasis 1 and 2 on 5.16.2.1.1, Voyage on 5.13.6, PW2 and Basic 1
  on 5.12.2.2. Emulator-checked only. The title bar clock redraws over Verso each
  minute on 5.13.6 (`verso-titlebar` shrinks it below 5.12.4).
- **Musl time zone:** the Kindle's `/etc/localtime` has an empty POSIX footer,
  which musl applies after the last transition (UTC); `clock.rs` reads the
  transitions itself.
- **Self-contained binary:** firmware updates can change `/usr/lib`, so
  everything (crengine, its libraries, FBInk, `libc++`) is statically linked.
- **Tested device (measured):** Paperwhite 6 (*Sangria*, platform *Bellatrix4*,
  MediaTek MT8113, ~957 MB RAM / ~620 MB free with Kindle UI, 1272×1696 @ 300
  dpi Y8, `hwtcon_v2`, white+warm 0..=24).
- **CPU (measured):** two cores, `ondemand` governor at 600 MHz–2 GHz. A page
  turn's short burst mostly runs at 600–1000 MHz, so CPU-bound steps (the
  framebuffer copy, the landscape turn) slow down when less work comes before
  them, and timings swing between sessions: compare builds in one session.
- **Model table ([kindle_profiles.rs](../crates/verso/src/platform/kindle_profiles.rs)):**
  19 Kindle models keyed by `FBInkState.device_id` with lights, ranges, page
  buttons and EPDC (`Imx` up to 2019 vs `Mtk` 2021+). Untested or unknown models
  run with a one-time notice; unknown IDs probe `flIntensity` /
  `currentAmberLevel`. Unsupported framebuffers or missing touchscreens draw a
  centred FBInk message and exit **`88`** (`EXIT_UNSUPPORTED`); the launcher
  saves a problem report, waits 8 s and restores Amazon's UI.

---

## 2. Display and FBInk

- Verso opens `/dev/fb0` through FBInk, writes directly into `fbink_get_fb_pointer`
  and submits dirty rects with `fbink_refresh(fd, y, x, w, h, &cfg)`.
- **Trust FBInk's viewport, not marketing specs:** PW6 specs list 1264×1680,
  while the real visible framebuffer is **1272×1696** with stride 1272 and
  virtual height 3392 **(measured)**. Init FBInk with `no_viewport = true` and
  subtract `view_vert_offset` from `view_vert_origin`: FBInk otherwise bakes
  bitmap-row centering into `view_vert_origin` (`+4` px on 1448 px panels, `+8`
  on 1648/1680/2480 px), pushing full refreshes past `yres` (MTK returns `EBADF`).
- **Pixel formats:** accepts 8-bit (`Y8`, honouring `inverted_grayscale`) and
  32-bit (`RGBA`/`RGB32`, `BGRA`/`BGR32`). On Colorsoft, `Writer` swizzles
  R↔B directly without reading `/dev/fb0`; landscape rotates into RAM first.
- **MediaTek `hwtcon_v2` (measured):** `is_mtk = 1`, `canRotate = 0` (software
  rotation), `hasEclipseWfm = 1`, `canHWInvert = 1`.
- **Upright `rotate` differs by model (reports):** 0 on Oasis 3, Colorsoft, PW6;
  3 on PW4, PW5, Basic 3, Basic 5. Amazon's UI on the Oasis turns it when held
  upside down (seen at launch too), so on the Oasis 3 Verso sets 0 at launch and
  hands the found value back at exit; elsewhere the launch value is upright. A
  wake restores the session's value.
- **Waveforms & completion:** monochrome uses `DU` (`Fast`), `GL16` (MTK) /
  non-flashing `GC16` (i.MX; `GL16` is from-white-only) (`Ui`), `REAGL` (`Page`)
  `GLRC16`/`GCC16` with `CFA_DEFAULT` **(to verify)**.
- **Dark waveforms need driver night mode on MT8110** (kernel `4.9.77`): with
  the driver in day mode, `GLKW16`/`GCK16` settle on a white screen, while
  `GRAYSCALE_8BIT_INVERTED` works (Basic 5 and PW5 tester reports). 8-bit mono
  MTK therefore uses driver night; on the PW6, Amazon's dark mode is that same
  flag (`2`, day is `1`), and Verso's switches, exit, sleep/wake and crash
  restores work **(measured)**. Colorsoft and Oasis 3 stay on `Eclipse`
  (software flip) **(to verify)**. Pictures send partial `GCK16`: the PW6
  accepts it **(measured)**; only changed pixels flashing, Colorsoft
  `GLRCK16`/`GCCK16` and ghosting are **(to verify)**.
- Full flashes (~200–400 ms **(measured)**) await completion lazily before the next
  write, sleep or exit.
- **ARM alignment gotcha (measured):** crengine's `alignas(16)` glyph-cache
  items crash on 8-byte `malloc` under NEON/Zig, so `crengine-sys/build.rs`
  patches a copy to use `posix_memalign`.

---

## 3. Input (evdev)

- Scans `/dev/input/event*` (`O_NONBLOCK | O_CLOEXEC`) for `ABS_MT_POSITION_X/Y`
  (PW6: `/dev/input/event1` `pt_mt`, raw `0..1271 × 0..1695`, no axis swap or
  mirroring **(measured)**).
- **MT Protocol B (measured):** uses `ABS_MT_SLOT`, `ABS_MT_TRACKING_ID` (`-1`
  on lift), `ABS_MT_POSITION_X/Y`, `SYN_REPORT` and `SYN_DROPPED`. PW6 emits no
  `BTN_TOUCH` and no single-touch `ABS_X/Y`.
- **No slots:** a Basic 3 (fw 5.18.1.1.1) has `cyttsp5_mt` without
  `ABS_MT_SLOT`; its lift is `BTN_TOUCH = 0`, per KOReader **(to verify)**. The
  same driver on the Oasis 3 has slots. Rules: `platform/touch.rs`.
- **Exclusive grab (`EVIOCGRAB`):** prevents Amazon's paused UI from queueing
  taps; the kernel releases it automatically on crash. Re-grabbing an
  already-held fd returns **`EBUSY`** **(measured)**, so `TouchInput` tracks
  grab state explicitly. Sleep keeps it.
- **Coordinate resync (measured):** evdev suppresses unchanged axes even across
  `EVIOCGRAB`. On startup, wake and `SYN_DROPPED`, `reset_contacts()` queries
  `EVIOCGMTSLOTS` and `EVIOCGABS(ABS_MT_SLOT)` so the first tap after wake does
  not land at zero on an unchanged axis. Kernel 3.0.35 lacks
  `EVIOCGMTSLOTS`, so a slot reports no touch until both axes are known.
- **Page-turn buttons:** probed only on profiles with `page_buttons` (or
  unknown models). `KEY_PAGEUP` (104) / `KEY_F23` (193) → previous and
  `KEY_PAGEDOWN` (109) / `KEY_YEN` (124) → next, swapped in landscape. Oasis
  models are the other way round: the top button sends 104 and goes forward
  (fw 5.18.2.1.1). Upside down and counter-clockwise reverse portrait and
  landscape; all but portrait are **(to verify)** on an Oasis. Any device that
  also exposes `KEY_POWER` (116) is **never grabbed**, so `powerd` keeps the
  power button.
- **Motion sensor (Oasis 3 report):** `bma2x2` is silent (sysfs `enable` 0;
  wrong evdev range), but its sysfs `value` reads live x y z (1 g ≈ 1024).
  `bma_interrupt` sends `ABS_PRESSURE` 15–22 (15 + orientation, bit 2 face
  down), one event per turn, while Amazon's UI is paused. 15 Portrait, 17 Landscape, 16 upside down, 18
  counter-clockwise is inferred **(to verify)**, as are the x/y signs, whether
  the code is current after a wake, and the Oasis 1 and 2.
- **Remotes** (rules in `platform/remote.rs`): the Kindle Click's virtual
  `kindle-input-pt` is absent on PW6 fw 5.18.5.0.1 **(measured)**, present on
  Basic 5 fw 5.20.1. Remotes are never grabbed; on PW6 Xorg doesn't open
  them **(measured)**, but HID Passthrough's udev rule can make it **(to verify)**.
  They come and go under any `eventN`;
  inotify on `/dev/input` (tmpfs) sees udev add them **(measured)**. uinput is at
  `/dev/input/uinput` on PW6, not `/dev/uinput` **(measured)**.

---

## 4. Launcher and Amazon UI coexistence

[verso.sh](../dist/kindle/verso/verso.sh) runs alongside Amazon's framework
rather than stopping it:

- **Self-copy & lock:** copies itself to `/tmp/verso-launcher-$$.sh` and `exec`s
  it so deploys/updates overwriting `/mnt/us/verso/verso.sh` (FUSE) cannot break
  teardown. Uses an atomic `/tmp` hard-link lock; refuses to start if Verso or
  KOReader (`reader.lua`) is running or `powerd state != active`.
- **Log:** UTC timestamps in `verso.log`. `verso/running` (boot id, start time)
  exists during a session so the next launch notes unended sessions and reboots.
- **Pause order** (flags set *before* acting so `trap restore EXIT` always undoes
  them): save the visible screen of `/dev/fb0` (`stride × yres`; the virtual
  buffer is twice as tall) to `/tmp/verso-fb.dump`, only if `/tmp` (a 64 MiB
  tmpfs) keeps 16 MiB free, then disable `pillow`
  (`disableEnablePillow disable`); below firmware 5.12.4 shrink the title bar
  to 1 px (`bin/verso-titlebar`, run from a `/tmp` copy): its clock is an X
  window `cvm` draws every minute, paused `awesome` or not, and `awesome` must
  still run to apply the resize (KOReader skips 5.12.4+: UI lockups on exit);
  `SIGSTOP` `awesome`, `SIGSTOP`
  `JunoStatusBarDriver` (separate `com.lab126.gtkstatusbar` X window on PW6
  **(measured)**; `/proc/comm` truncated to `JunoStatusBarDr`), `SIGSTOP`
  `volumd` (keeps `/mnt/us` mounted if USB is plugged in).
- **Restore order** (ignores signals): `SIGCONT` `JunoStatusBarDriver` and
  `awesome`, restore `/tmp/verso-fb.dump`, re-enable `pillow`, start
  `app://com.lab126.booklet.home`, restore the title bar, clear stray `preventScreenSaver` or port-80
  firewall markers, finish log writes, **then `SIGCONT volumd` last** (a pending
  USB plug may unmount `/mnt/us` immediately).
- **Sleep screen:** Verso draws its own and `awesome` stays paused: resuming it
  for Amazon's screensaver (up to 0.1.0-beta.16; `verso.sh` still answers its
  signals) flashed Amazon's UI, and Home (`KPPMainApp`, never paused) redrew
  over Verso 0.3–0.5 s after the wake frame **(measured)**.
- **Exit codes & updates:** `0` normal, `85` install staged update, `86` go back
  to `update/previous/`, `87` restart without saving (protocol 2, after
  developer live-data edits), `88` unsupported hardware. Updates use empty
  renamed journal files (`journal-install` / `rollback` / `cleanup`) + `sync`
  and a 120 s trial waiting for `/tmp/verso-started`; crash, hang or two
  interrupted starts roll back automatically. Non-zero/signal/panic exits write
  a crash report via `tools/report.sh`.
- **`documents/` `fscrypt` boundary (measured):** on MTP Kindles `/mnt/us/documents`
  is ext4 `fscrypt`-encrypted while `/mnt/us/verso` is not, so cross-directory
  `rename(2)` fails with `EPERM` on kernel 4.9 (and falls back non-atomically
  via `EXDEV` on 5.15); `verso.sh` and `deploy.sh` copy into a hidden `.tmp`
  file inside `documents/` and rename in-place.
- **Direct library scriptlet (`documents/Verso.sh`, measured):** `SH_Integration`
  scans only the first 6 lines (`# Name:`, `# Author:`, `# DontUseFBInk`,
  `# Icon: data:image/…` base64), unloads via `kill -9` on pause and loops
  `sleep(1)` → `waitpid` → `popAppHistory`. `Verso.sh` detaches via `setsid`,
  exits `0` and waits for `sh_integration_launcher` to exit and `activeApp` to
  clear (+200 ms) before `exec`ing `verso.sh`.
- **KPM `.kpkg` (5.19.4+):** KUAL is broken on 5.19.4+ and `.sh` indexing can be
  unreliable; releases ship `verso-<version>.kpkg` (manifest v2, `kindlehf`)
  with POSIX `sh` hooks (`launch.sh` shares the `SH_Integration` handoff;
  `uninstall.sh` keeps `verso/data/` and `verso/ssh/`).

---

## 5. Power, frontlight, battery and USB

- **Power events:** child `lipc-wait-event -m com.lab126.powerd`
  (`PR_SET_PDEATHSIG(SIGTERM)`) streams `goingToScreenSaver`,
  `outOfScreenSaver`, `exitingScreenSaver`, `wakeupFromSuspend`, `charging`,
  `notCharging` and `battLevelChanged`, plus the suspend stages
  (`readyToSuspend`, `suspending`, `resuming`, …), which are only logged: every
  powerd event goes in the log at info from `goingToScreenSaver` until 30 s
  after `outOfScreenSaver`. A second listener takes `com.lab126.hal` USB events.
- **Software power button (measured, PW6):** `lipc-set-prop com.lab126.powerd
  powerButton 1` sleeps or wakes as the button does, with the same events; the
  Sleep tile uses it.
- **Late wake banner cleanup:** every wake schedules a forced `Ui` rewrite of
  the panel's bottom 10% after **1.5 s** (rescheduled by `exitingScreenSaver` /
  `wakeupFromSuspend`) to clear Amazon's post-hibernation banner. Short wake
  verified **(measured)**; overnight hibernation remains **(to verify)**.
- **Frontlight:** controlled through `lipc` (`com.lab126.powerd flIntensity`
  and `currentAmberLevel`, 0..=24 **(measured)**) rather than writing sysfs
  directly, so Verso does not fight `powerd`. Read off-thread at startup.
- **Keep-awake gotcha (measured):** `preventScreenSaver=1` (used during update
  downloads, guarded by `update/awake`) makes `powerd` ignore the power button.
  Wi-Fi transfer therefore calls `touchScreenSaverTimeout 1` every 60 s instead,
  keeping the power button and magnetic cover working.
- **Battery & USB (measured):** reads `/sys/class/power_supply/` (<1 ms vs
  ~29 ms per `lipc-get-prop`): first `Battery` supply (`bd71827_bat`) for
  capacity/charging, first `Mains`/`USB`/`USB_DCP`/`USB_CDP` supply
  (`bd71827_ac`) for cable presence. Ignores `Wireless` and `USB_WET`
  (`max20342_moisture`). `USB_DCP` (wall charger) never triggers the computer
  prompt. `Mains` may be either; on an Oasis 3 wall charger powerd's `usb` is true
  too **(measured)**. If `/lib/udev/bin/notifyusb` sends `usbConfigured` (a host
  configured the gadget), only that makes `Mains` a computer; on MTP firmware
  (PW6) it needs the stopped `volumd`, so powerd's `usb` decides, asked only after
  cable events and wake. Battery `status` turns `Charging` ~0.2 s *after* powerd's `charging`,
  and unplugging reads `Mains` online for 0.1–0.2 s **(measured)**, so reads repeat
  after each cable event. Without sysfs: `battStateInfo`, `battLevel`, `isCharging`.

---

## 6. Wi-Fi, firewall, mDNS, SSH and diagnostics

- **Wi-Fi:** enables `com.lab126.cmd wirelessEnable` *before*
  `com.lab126.wifid enable` (reversed when disabling), then polls `wifid` up to
  2 s because it applies asynchronously **(measured)**. `wirelessEnable 1` alone
  also sets `wifid enable` back to 1. From airplane mode, an address takes 5–9 s,
  and the default route can follow it: a request in between gets "network
  unreachable" **(measured, one network)**. Reads `wlan0` IP via `getifaddrs` so
  gateway-less networks work. After wake, Wi-Fi takes ~50–60 s to reconnect
  **(measured)**. `wifid enable 0` alone doesn't stay off while `wirelessEnable`
  is 1: Wi-Fi is back on within 1 s (Verso running, **measured**).
- **Bluetooth:** `com.lab126.btfd`: `BTstate` 0 off / 1 on, `BTenable` `1:1` / `0:1`
  **(measured, PW6)**. `btfd` queues switches and reconnects remembered devices
  itself; turning off just after on took ~20 s, with `BTstate` still 1 meanwhile; requests
  run in order **(measured)**. Airplane mode (our Wi-Fi off) takes Bluetooth down
  about 0.9 s later. A `BTenable 1:1` sent before it reads 0 is lost; sent after,
  it's back in 1–2.5 s and Wi-Fi stays off, also through a short sleep and wake.
  With nothing connected, its cost is within the noise **(measured, nothing paired)**.
- **Firewall:** Kindle drops inbound TCP/UDP by default. Verso adds/removes
  `iptables` `INPUT`/`OUTPUT` `conntrack` rules for port 2222 (SSH) and port 80
  (Wi-Fi transfer, cleaned up by `verso.sh` via `/tmp/verso-transfer-firewall`
  on crash), and `verso-mdns` manages UDP 5353 on `wlan0`.
- **Dropbear keys workaround (measured):** `/mnt/us` (FUSE `0777`), `/tmp` and
  `/tmp/root` all fail Dropbear's strict ancestor permission check. Verso copies
  `verso/ssh/authorized_keys` into a `0700` `/tmp/verso-ssh` folder and runs
  upstream Dropbear detached with `-F -D .` (relative path checks only `.`),
  sharing `/tmp/dropbear_koreader.pid` on port 2222 so Verso and KOReader see
  and can stop each other's server.
- **Hardware diagnostics & crash context:** [collect-diagnostics.sh](../scripts/collect-diagnostics.sh)
  is pure POSIX `sh` + BusyBox `awk`, bounds platform queries to 3 s, works
  without installing Verso, and exposes `--identity` (extracting only the
  non-PII 2–3 char model code from `/proc/usid` and the single firmware string
  from `/etc/prettyversion.txt`, never full serials). `verso.sh` logs that
  environment stamp, run duration and byte count, and on fatal-signal crashes
  appends filtered `dmesg` fault/OOM lines. `logging.rs` logs fatal signals
  (registers, a raw backtrace whose addresses go straight into `addr2line`) and
  dies with the first one, even if the handler faults.
