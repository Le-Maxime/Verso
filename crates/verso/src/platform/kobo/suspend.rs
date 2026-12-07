//! What the Kobo's sleep machine (`kobo_sleep.rs`) asks of the device: the
//! kernel's suspend files, the RTC's power-off alarm, the clock after a
//! resume, and powering off. The steps are KOReader's (`Kobo:suspend` and
//! `Kobo:resume` in `frontend/device/kobo/device.lua`, `ffi/rtc.lua` for
//! the alarm).

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::time::Duration;

const STATE_EXTENDED: &str = "/sys/power/state-extended";
const STATE: &str = "/sys/power/state";
const RTC: &str = "/dev/rtc0";

/// An alarm this close to the time of a resume is what woke the device
/// (KOReader's `validateWakeupAlarmByProximity` allows a minute too).
const ALARM_PROXIMITY: i64 = 60;

/// Tells the kernel a suspend is coming (1) or over (0); the drivers get
/// ready for it, as under Nickel.
pub fn state_extended(on: bool) -> io::Result<()> {
    std::fs::write(STATE_EXTENDED, if on { "1" } else { "0" })
}

/// `sync`, then suspends to RAM. Returns after the device wakes, or at
/// once with the kernel's refusal (`EBUSY` when a driver is busy).
pub fn suspend() -> io::Result<()> {
    // SAFETY: sync(2) takes no arguments and can't fail.
    unsafe { libc::sync() };
    std::fs::write(STATE, "mem")
}

/// After a resume: the drivers back to normal, then the system clock set
/// from the RTC, which kept time while the CPU was off.
pub fn after_resume() {
    if let Err(e) = state_extended(false) {
        log::warn!("writing 0 to {STATE_EXTENDED}: {e}");
    }
    std::thread::sleep(Duration::from_millis(100));
    if let Err(e) = set_clock_from_rtc() {
        log::warn!("setting the clock from the RTC: {e}");
    }
}

/// `struct rtc_time`, the fields of `struct tm` the RTC keeps (UTC).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct RtcTime {
    sec: libc::c_int,
    min: libc::c_int,
    hour: libc::c_int,
    mday: libc::c_int,
    mon: libc::c_int,
    year: libc::c_int,
    wday: libc::c_int,
    yday: libc::c_int,
    isdst: libc::c_int,
}

/// `struct rtc_wkalrm`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct RtcWakeAlarm {
    enabled: u8,
    pending: u8,
    time: RtcTime,
}

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((b'p' as u32) << 8) | nr
}
const RTC_RD_TIME: u32 = ioc(2, 0x09, size_of::<RtcTime>());
const RTC_WKALM_SET: u32 = ioc(1, 0x0f, size_of::<RtcWakeAlarm>());
const RTC_WKALM_RD: u32 = ioc(2, 0x10, size_of::<RtcWakeAlarm>());

fn rtc() -> io::Result<File> {
    File::open(RTC)
}

/// The RTC's time, in seconds since the epoch.
fn rtc_now(rtc: &File) -> io::Result<i64> {
    let mut t = RtcTime::default();
    // SAFETY: RTC_RD_TIME writes one struct rtc_time, the size in the request.
    if unsafe { libc::ioctl(rtc.as_raw_fd(), RTC_RD_TIME as _, &mut t as *mut RtcTime) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: tm is plain old data; zero is a valid value for every field.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_sec, tm.tm_min, tm.tm_hour, tm.tm_mday, tm.tm_mon, tm.tm_year) =
        (t.sec, t.min, t.hour, t.mday, t.mon, t.year);
    // SAFETY: tm is a valid, initialised struct tm.
    Ok(unsafe { libc::timegm(&mut tm) } as i64)
}

fn set_wake_alarm(rtc: &File, alarm: &RtcWakeAlarm) -> io::Result<()> {
    // SAFETY: RTC_WKALM_SET reads one struct rtc_wkalrm, the size in the request.
    if unsafe { libc::ioctl(rtc.as_raw_fd(), RTC_WKALM_SET as _, alarm as *const RtcWakeAlarm) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Sets the RTC to wake the device `after` from now; returns when, in
/// the RTC's seconds since the epoch.
pub fn set_alarm(after: Duration) -> io::Result<i64> {
    let rtc = rtc()?;
    let at = rtc_now(&rtc)? + after.as_secs() as i64;
    // SAFETY: tm is plain old data; gmtime_r fills it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = at.try_into().map_err(|_| io::Error::other("the alarm time is out of range"))?;
    // SAFETY: both pointers are valid for the call.
    if unsafe { libc::gmtime_r(&t, &mut tm) }.is_null() {
        return Err(io::Error::other("the alarm time is out of range"));
    }
    let time = RtcTime {
        sec: tm.tm_sec,
        min: tm.tm_min,
        hour: tm.tm_hour,
        mday: tm.tm_mday,
        mon: tm.tm_mon,
        year: tm.tm_year,
        wday: -1,
        yday: -1,
        isdst: -1,
    };
    set_wake_alarm(&rtc, &RtcWakeAlarm { enabled: 1, pending: 0, time })?;
    Ok(at)
}

/// Switches the alarm off. The kernel validates the time of every
/// `RTC_WKALM_SET`, so an all-zero alarm is refused (`EINVAL`) and the old one
/// stays armed: write back the alarm the RTC holds with `enabled` cleared.
pub fn cancel_alarm() -> io::Result<()> {
    let rtc = rtc()?;
    let mut alarm = RtcWakeAlarm::default();
    // SAFETY: RTC_WKALM_RD writes one struct rtc_wkalrm, the size in the request.
    if unsafe { libc::ioctl(rtc.as_raw_fd(), RTC_WKALM_RD as _, &mut alarm as *mut RtcWakeAlarm) } < 0 {
        return Err(io::Error::last_os_error());
    }
    alarm.enabled = 0;
    set_wake_alarm(&rtc, &alarm)
}

/// Whether the alarm set for `at` is what woke the device.
pub fn alarm_due(at: i64) -> bool {
    match rtc().and_then(|rtc| rtc_now(&rtc)) {
        Ok(now) => now + ALARM_PROXIMITY >= at,
        Err(e) => {
            log::warn!("reading the RTC: {e}");
            false
        }
    }
}

/// KOReader's `RTC:HCToSys`.
fn set_clock_from_rtc() -> io::Result<()> {
    let now = rtc_now(&rtc()?)?;
    let tv_sec = now.try_into().map_err(|_| io::Error::other("the RTC's time is out of range"))?;
    let tv = libc::timeval { tv_sec, tv_usec: 0 };
    // SAFETY: tv is valid; the time zone argument may be null.
    if unsafe { libc::settimeofday(&tv, std::ptr::null()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Starts the power-off: `poweroff` on MediaTek, `poweroff -f` on i.MX, as
/// KOReader does.
pub fn power_off(mtk: bool) -> io::Result<()> {
    // SAFETY: sync(2) takes no arguments and can't fail.
    unsafe { libc::sync() };
    let mut command = std::process::Command::new("poweroff");
    if !mtk {
        command.arg("-f");
    }
    command.spawn().map(drop)
}
