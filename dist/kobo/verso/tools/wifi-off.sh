#!/bin/sh
# Turns Wi-Fi fully off. Verso runs it before every suspend and when the
# reader turns Wi-Fi off (platform/wifi/mod.rs), and the launcher before
# restarting Nickel, which misbehaves if it starts with Wi-Fi up. Ported
# from KOReader's platform/kobo/disable-wifi.sh and nickel.sh (Copyright (C)
# the KOReader contributors, AGPL-3.0-or-later,
# https://github.com/koreader/koreader), under the same licence as Verso.
#
# Needs WIFI_MODULE, INTERFACE and PLATFORM, which the launcher takes from
# Nickel's environment. VERSO, Verso's binary, powers the chip down through
# ntx_io on moal and on models without sdio_wifi_pwr.ko.
PATH="/sbin:/bin:/usr/sbin:/usr/bin:${PATH}"
VERSO="${VERSO:-$(dirname "$0")/../verso}"

grep -q "^${WIFI_MODULE} " /proc/modules || exit 0
IF="${INTERFACE:-wlan0}"
# FW 5 says eth0 while the interface is wlan0.
[ -e "/sys/class/net/${IF}" ] || IF=wlan0

killall -q -TERM restore-wifi-async.sh enable-wifi.sh obtain-ip.sh

# Releasing the lease may empty resolv.conf; keep the network's.
cp -a /etc/resolv.conf /tmp/resolv.verso
old_hash="$(md5sum /etc/resolv.conf | cut -f1 -d' ')"
if [ -x /sbin/dhcpcd ]; then
    dhcpcd -d -k "${IF}"
    killall -q -TERM udhcpc default.script
else
    killall -q -TERM udhcpc default.script dhcpcd
fi
n=0
while pidof udhcpc >/dev/null 2>&1 && [ "${n}" -lt 20 ]; do
    usleep 250000
    n=$((n + 1))
done
if [ "$(md5sum /etc/resolv.conf | cut -f1 -d' ')" != "${old_hash}" ]; then
    mv -f /tmp/resolv.verso /etc/resolv.conf
else
    rm -f /tmp/resolv.verso
fi

wpa_cli -i "${IF}" terminate
[ "${WIFI_MODULE}" = dhd ] && wlarm_le -i "${IF}" down
if [ -e "/sys/class/net/${IF}" ]; then
    ifconfig "${IF}" down 2>/dev/null
fi

case "${WIFI_MODULE}" in
    moal)
        usleep 250000
        rmmod moal
        if grep -q "^mlan " /proc/modules; then
            usleep 250000
            rmmod mlan
        fi
        usleep 250000
        "${VERSO}" --wifi-chip off
        ;;
    wlan_drv_gen4m)
        # MediaTek: the module stays loaded; unloading it can reboot the Kobo.
        echo 0 >/dev/wmtWifi
        ;;
    *)
        usleep 250000
        rmmod "${WIFI_MODULE}"
        if grep -q "^sdio_wifi_pwr " /proc/modules; then
            usleep 250000
            rmmod sdio_wifi_pwr
        fi
        # Models without the power module take an ioctl.
        if [ ! -e "/drivers/${PLATFORM}/wifi/sdio_wifi_pwr.ko" ]; then
            usleep 250000
            "${VERSO}" --wifi-chip off
        fi
        ;;
esac
exit 0
