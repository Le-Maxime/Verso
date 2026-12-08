//! Coalescing background writer for the Kindle's frontlight (`flIntensity` and
//! `currentAmberLevel` via `lipc-set-prop`).
//!
//! Each `lipc-set-prop` call takes ~29 ms, so running it on the UI thread stalls
//! slider drags. A single long-lived thread (`verso-light`) owns the writes and
//! keeps only the newest pending value, sending only the channels that changed
//! since the last successful write.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;

use anyhow::Result;

use super::Frontlight;
use super::kindle_profiles::Lights;

const THREAD_NAME: &str = "verso-light";

struct State {
    pending: Option<Frontlight>,
    reset: bool,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
}

/// Long-lived writer thread that applies only the newest pending frontlight level.
pub struct FrontlightWriter {
    lights: Lights,
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}

impl FrontlightWriter {
    pub fn start(
        lights: Lights,
        mut set_prop: impl FnMut(&'static str, u8) -> Result<()> + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { pending: None, reset: false, stop: false }),
            cv: Condvar::new(),
        });
        let worker = shared.clone();
        let join = std::thread::Builder::new().name(THREAD_NAME.into()).spawn(move || {
            let mut sent: Option<Frontlight> = None;
            loop {
                let next = {
                    let mut state = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
                    loop {
                        if state.reset {
                            state.reset = false;
                            sent = None;
                        }
                        if let Some(value) = state.pending.take() {
                            break Some(value);
                        }
                        if state.stop {
                            break None;
                        }
                        state = worker.cv.wait(state).unwrap_or_else(PoisonError::into_inner);
                    }
                };
                let Some(value) = next else { break };
                let (brightness, warmth) = Lights::changes(sent.take(), value);
                let mut ok = true;
                if let Some(b) = brightness
                    && let Err(e) = set_prop("flIntensity", b)
                {
                    log::error!("{e:#}");
                    ok = false;
                }
                if ok
                    && let Some(w) = warmth
                    && let Err(e) = set_prop("currentAmberLevel", w)
                {
                    log::error!("{e:#}");
                    ok = false;
                }
                if ok {
                    sent = Some(value);
                }
            }
        })?;
        Ok(Self { lights, shared, join: Some(join) })
    }

    /// Queues a frontlight level, replacing any unapplied pending value.
    pub fn set(&self, value: Frontlight) {
        let value = self.lights.clamp(value);
        let mut state = self.shared.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.pending = Some(value);
        self.shared.cv.notify_one();
    }

    /// Drops any pending write and clears the last-sent cache (e.g. after wake,
    /// when powerd may have changed the light) so the next `set` sends both channels.
    pub fn reset(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.reset = true;
        state.pending = None;
        self.shared.cv.notify_one();
    }
}

impl Drop for FrontlightWriter {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.stop = true;
            self.shared.cv.notify_one();
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::kindle_profiles::lookup;
    use std::sync::mpsc;

    fn pw6_lights() -> Lights {
        Lights::for_profile(lookup(0xC89))
    }

    fn light(brightness: u8, warmth: Option<u8>) -> Frontlight {
        Frontlight { brightness, warmth }
    }

    #[test]
    fn coalesces_pending_values_and_sends_only_changed_channels() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let mut first = true;

        let writer = FrontlightWriter::start(pw6_lights(), move |name, value| {
            assert_eq!(std::thread::current().name(), Some(THREAD_NAME));
            recorded.lock().unwrap().push((name, value));
            if first {
                first = false;
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            }
            Ok(())
        })
        .unwrap();

        writer.set(light(10, Some(4)));
        entered_rx.recv().unwrap();

        // While the first write is blocked, intermediate slider steps collapse
        // to the newest value (clamped to the model's 0..=24 range).
        writer.set(light(12, Some(4)));
        writer.set(light(15, Some(4)));
        writer.set(light(30, Some(4)));

        release_tx.send(()).unwrap();
        drop(writer);

        assert_eq!(*calls.lock().unwrap(), vec![("flIntensity", 10), ("currentAmberLevel", 4), ("flIntensity", 24)]);
    }

    #[test]
    fn failed_write_clears_sent_cache_for_next_update() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let mut attempt = 0usize;

        let writer = FrontlightWriter::start(pw6_lights(), move |name, value| {
            recorded.lock().unwrap().push((name, value));
            attempt += 1;
            match attempt {
                // First attempt: flIntensity fails, so warmth is skipped.
                1 => {
                    done_tx.send(()).unwrap();
                    anyhow::bail!("simulated flIntensity failure")
                }
                // Second attempt: flIntensity succeeds, warmth fails.
                3 => {
                    done_tx.send(()).unwrap();
                    anyhow::bail!("simulated currentAmberLevel failure")
                }
                _ => Ok(()),
            }
        })
        .unwrap();

        writer.set(light(10, Some(4)));
        done_rx.recv().unwrap();

        writer.set(light(10, Some(4)));
        done_rx.recv().unwrap();

        writer.set(light(10, Some(4)));
        drop(writer);

        assert_eq!(
            *calls.lock().unwrap(),
            vec![
                ("flIntensity", 10),
                ("flIntensity", 10),
                ("currentAmberLevel", 4),
                ("flIntensity", 10),
                ("currentAmberLevel", 4),
            ]
        );
    }

    #[test]
    fn reset_drops_pending_and_resends_both_channels() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (warmth_tx, warmth_rx) = mpsc::channel();
        let mut call_num = 0usize;

        let writer = FrontlightWriter::start(pw6_lights(), move |name, value| {
            recorded.lock().unwrap().push((name, value));
            call_num += 1;
            if call_num == 1 {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            } else if call_num == 2 {
                warmth_tx.send(()).unwrap();
            }
            Ok(())
        })
        .unwrap();

        writer.set(light(10, Some(4)));
        entered_rx.recv().unwrap();

        // Queued before wake, then dropped by reset().
        writer.set(light(15, Some(6)));
        writer.reset();

        release_tx.send(()).unwrap();
        warmth_rx.recv().unwrap();

        // Same value as before reset must resend both channels.
        writer.set(light(10, Some(4)));
        drop(writer);

        assert_eq!(
            *calls.lock().unwrap(),
            vec![("flIntensity", 10), ("currentAmberLevel", 4), ("flIntensity", 10), ("currentAmberLevel", 4),]
        );
    }

    #[test]
    fn drop_without_writes_exits_cleanly() {
        let writer = FrontlightWriter::start(pw6_lights(), |_, _| Ok(())).unwrap();
        drop(writer);
    }
}
