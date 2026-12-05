#!/bin/sh
# Turns Wi-Fi fully off. Nickel misbehaves if it starts with Wi-Fi up, so the
# launcher runs this before restarting it. Ported from KOReader's
# platform/kobo/nickel.sh (Copyright (C) the KOReader contributors,
# AGPL-3.0-or-later, https://github.com/koreader/koreader), under the same
# licence as Verso.
#
# Needs WIFI_MODULE, INTERFACE and PLATFORM, which the launcher takes from
# Nickel's environment. The NXP moal module, and models without
# sdio_wifi_pwr.ko, power the chip down with an ntx_io ioctl that Verso has
# no tool for yet; there the chip stays powered until Nickel turns it off.
PATH="/sbin:/bin:/usr/sbin:/usr/bin:${PATH}"

grep -q "^${WIFI_MODULE} " /proc/modules || exit 0
IF="${INTERFACE:-eth0}"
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
ifconfig "${IF}" down

case "${WIFI_MODULE}" in
    moal)
        usleep 250000
        rmmod moal
        if grep -q "^mlan " /proc/modules; then
            usleep 250000
            rmmod mlan
        fi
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
        ;;
esac
exit 0
