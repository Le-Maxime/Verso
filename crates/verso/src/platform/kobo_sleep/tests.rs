use super::*;

fn t0() -> Instant {
    Instant::now()
}

fn s(secs: f64) -> Duration {
    Duration::from_secs_f64(secs)
}

#[test]
fn power_button_toggles_on_a_short_release_and_powers_off_once_on_a_hold() {
    let now = t0();
    let mut b = PowerButton::default();
    b.down(now);
    assert_eq!(b.tick(now + s(1.9)), None);
    assert_eq!(b.up(), Some(Press::Toggle), "released before 2 s");
    assert_eq!(b.up(), None, "a release without a press");

    b.down(now);
    b.down(now + s(1.0)); // a second down keeps the first time
    assert_eq!(b.deadline(), Some(now + HOLD_TO_POWER_OFF));
    assert_eq!(b.tick(now + s(2.0)), Some(Press::PowerOff));
    assert_eq!(b.tick(now + s(5.0)), None, "once per hold");
    assert_eq!(b.deadline(), None);
    assert_eq!(b.up(), None, "the hold's release doesn't toggle");
}

/// A suspend that resumes on its own: `Prepare`, the settle, `Suspend`.
fn suspend_once(z: &mut Sleeper, at: Instant) -> Instant {
    let settled = at + SETTLE;
    z.prepared(true, at);
    assert_eq!(z.tick(settled, false), Some(Action::Suspend));
    assert_eq!(z.suspended(Ok(false), settled), None);
    settled
}

#[test]
fn sleep_follows_the_cover_the_button_and_the_idle_timer() {
    let now = t0();
    let mut z = Sleeper::new(Timeouts::default(), false, now);
    // The cover: closed sleeps, opened wakes, even while settling.
    assert_eq!(z.cover(true, now), Some(Action::Sleep));
    assert_eq!(z.cover(true, now), None);
    assert_eq!(z.screen_shown(now), Some(Action::Prepare { first: true }));
    z.prepared(true, now);
    assert_eq!(z.cover(false, now + s(1.0)), Some(Action::Wake));
    assert!(z.awake());

    // The button: a short press sleeps; after the suspend it wakes.
    z.power(true, now);
    assert_eq!(z.power(false, now + s(0.2)), Some(Action::Sleep));
    assert_eq!(z.screen_shown(now), Some(Action::Prepare { first: true }));
    let resumed = suspend_once(&mut z, now);
    z.power(true, resumed);
    assert_eq!(z.power(false, resumed + s(0.1)), Some(Action::Wake));

    // The idle timer: activity restarts it, keep awake stops it.
    let idle = Timeouts::default().sleep.unwrap();
    let later = now + s(100.0);
    z.activity(later);
    assert_eq!(z.deadline(false), Some(later + idle));
    assert_eq!(z.deadline(true), None);
    assert_eq!(z.tick(later + idle, true), None);
    assert_eq!(z.tick(later + idle - s(1.0), false), None);
    assert_eq!(z.tick(later + idle, false), Some(Action::Sleep));

    // Never sleep (AutoSleepMinutes=0): no idle deadline.
    let never = Sleeper::new(Timeouts { sleep: None, ..Timeouts::default() }, false, now);
    assert_eq!(never.deadline(false), None);
}

#[test]
fn a_hold_powers_off_after_the_sleep_screen() {
    let now = t0();
    let mut z = Sleeper::new(Timeouts::default(), false, now);
    // Awake: the sleep screen first, then the power-off.
    z.power(true, now);
    assert_eq!(z.tick(now + HOLD_TO_POWER_OFF, false), Some(Action::Sleep));
    assert_eq!(z.power(false, now + s(3.0)), None);
    assert_eq!(z.screen_shown(now + s(3.0)), Some(Action::PowerOff));
    assert_eq!(z.cover(false, now + s(4.0)), None, "nothing wakes it while powering off");

    // Asleep: at once.
    let mut z = Sleeper::new(Timeouts::default(), false, now);
    z.sleep_tile();
    z.screen_shown(now);
    let resumed = suspend_once(&mut z, now);
    z.power(true, resumed);
    assert_eq!(z.tick(resumed + HOLD_TO_POWER_OFF, false), Some(Action::PowerOff));

    // The power-off alarm woke it.
    let mut z = Sleeper::new(Timeouts::default(), false, now);
    z.sleep_tile();
    z.screen_shown(now);
    z.prepared(true, now);
    assert_eq!(z.suspended(Ok(true), now + SETTLE), Some(Action::PowerOff));
}

#[test]
fn a_refused_suspend_is_tried_again_with_the_alarm_set_once() {
    let now = t0();
    let mut z = Sleeper::new(Timeouts::default(), false, now);
    z.sleep_tile();
    assert_eq!(z.screen_shown(now), Some(Action::Prepare { first: true }));
    z.prepared(true, now);
    assert_eq!(z.tick(now + SETTLE, false), Some(Action::Suspend));
    // EBUSY: prepare again after RETRY.
    let refused = now + SETTLE;
    assert_eq!(z.suspended(Err(()), refused), None);
    assert_eq!(z.tick(refused + RETRY - s(0.1), false), None);
    assert_eq!(z.tick(refused + RETRY, false), Some(Action::Prepare { first: false }));
    // A failed state-extended write is retried too.
    z.prepared(false, refused + RETRY);
    assert_eq!(z.state(), State::Retrying { at: refused + RETRY + RETRY });
}

#[test]
fn mediatek_never_suspends_while_plugged_in() {
    let now = t0();
    let mut z = Sleeper::new(Timeouts::default(), true, now);
    z.sleep_tile();
    assert_eq!(z.screen_shown(now), Some(Action::ReadPlugged));
    assert_eq!(z.plugged(true, now), None);
    assert_eq!(z.tick(now + PLUGGED_RECHECK, false), Some(Action::ReadPlugged));
    assert_eq!(z.plugged(true, now + PLUGGED_RECHECK), None);
    assert_eq!(z.plugged(false, now + s(15.0)), Some(Action::Prepare { first: true }));
    // Plugged in while settling (a power event): no suspend.
    z.prepared(true, now + s(15.0));
    assert_eq!(z.plugged(true, now + s(16.0)), None);
    assert_eq!(z.state(), State::Plugged { at: now + s(16.0) + PLUGGED_RECHECK });
    // i.MX suspends plugged in.
    let mut z = Sleeper::new(Timeouts::default(), false, now);
    z.sleep_tile();
    assert_eq!(z.screen_shown(now), Some(Action::Prepare { first: true }));
    assert_eq!(z.plugged(true, now), None);
}

#[test]
fn the_wakeup_guard_suspends_again_until_its_limit() {
    let now = t0();
    let mut z = Sleeper::new(Timeouts::default(), false, now);
    z.sleep_tile();
    z.screen_shown(now);
    let mut at = now;
    for _ in 1..GUARD_TRIES {
        let resumed = suspend_once(&mut z, at);
        assert_eq!(z.tick(resumed + GUARD - s(0.1), false), None);
        at = resumed + GUARD;
        assert_eq!(z.tick(at, false), Some(Action::Prepare { first: false }));
    }
    let resumed = suspend_once(&mut z, at);
    assert_eq!(z.tick(resumed + GUARD, false), None);
    assert_eq!(z.state(), State::GaveUp);
    assert_eq!(z.deadline(false), None);
    // The user wakes it, and the count starts over.
    z.power(true, resumed + s(100.0));
    assert_eq!(z.power(false, resumed + s(100.1)), Some(Action::Wake));
    z.sleep_tile();
    z.screen_shown(now);
    let resumed = suspend_once(&mut z, now);
    assert_eq!(z.tick(resumed + GUARD, false), Some(Action::Prepare { first: false }));
}

#[test]
fn nickel_timeouts_come_from_power_options() {
    let default = Timeouts::default();
    let min = |m: u64| Some(Duration::from_secs(m * 60));
    let cases = [
        ("", default),
        (
            "[PowerOptions]\nAutoSleepMinutes=30\nAutoOffMinutes=1440\n",
            Timeouts { sleep: min(30), power_off: min(1440) },
        ),
        ("[PowerOptions]\nAutoSleepMinutes=0\nAutoOffMinutes=0\n", Timeouts { sleep: None, power_off: None }),
        ("[Other]\nAutoSleepMinutes=5\n[PowerOptions]\nAutoOffMinutes=x\n", default),
        ("[PowerOptions]\r\nAutoSleepMinutes = 5\r\n", Timeouts { sleep: min(5), ..default }),
    ];
    for (conf, want) in cases {
        assert_eq!(Timeouts::from_conf(conf), want, "{conf:?}");
    }
}
