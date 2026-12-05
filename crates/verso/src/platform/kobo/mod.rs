//! Kobo backend, written so far up to input (the kobo-support plan, Phase
//! 4). `open` identifies the device through FBInk and names it; a model
//! Verso refuses (sunxi, or older than 2018) gets the Unsupported screen.
//! Otherwise the display switches to 8 bpp (32 on color panels) at the
//! canonical upright rotation and follows Kobo's waveform rules
//! (`eink::display`).
//!
//! Input comes from Verso's own evdev scan (`eink::input::open_kobo`): the
//! touchscreen, read by the model's protocol with FBInk's axis flags, and
//! the NTX device's page buttons and gyro. `poll` waits on those and the
//! wake `eventfd`. The gyro's turns go out as `Event::Turned` only while
//! auto-rotate is on; the last one read is kept for `held_orientation` and
//! for switching auto-rotate on. Sleep, the power button, battery, light and
//! Wi-Fi come in later phases.

use std::collections::VecDeque;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use fbink_sys as fb;

use super::eink::display::{Display, Setup, hwtcon_night};
pub use super::eink::display::{restore_fb_bpp, restore_fb_rotate};
use super::eink::event_loop::{
    drain_wake, fd_waker, install_signal_handlers, new_wake_fd, poll_fds, take_quit, wait_ms,
};
use super::eink::input::{self, KeySource, TouchInput};
use super::remote::Gate;
use super::touch::Mapping;
use super::waveform::{Column, GRAYSCALE_8BIT_INVERTED};
use super::{DeviceInfo, DeviceModel, Event, FrameCheck, Orientation, Platform, Update, Waker, kobo_profiles};
use crate::gfx::Canvas;

/// FBInk's canonical upright rotation (`FB_ROTATE_UR`), which keeps the
/// touch transform the same on every model.
const CANONICAL_UPRIGHT: u8 = 0;

pub struct Kobo {
    info: DeviceInfo,
    model: DeviceModel,
    /// The profile's facts for the session header.
    profile_line: String,
    display: Display,
    wake_fd: std::sync::Arc<std::os::fd::OwnedFd>,
    touch: TouchInput,
    /// The devices with page buttons or the gyro (usually one, the NTX
    /// device); one that fails is dropped.
    keys: Vec<KeySource>,
    gate: Gate,
    auto_rotate: bool,
    queue: VecDeque<Event>,
}

pub fn open() -> Result<Box<dyn Platform>> {
    Ok(Box::new(Kobo::open()?))
}

/// Puts the MediaTek driver's night mode back (called by the launcher on
/// crash cleanup with the marker's value; night mode is off unless it says
/// `GRAYSCALE_8BIT_INVERTED`). Nothing to do on i.MX.
pub fn restore_fb_grayscale(value: u8) {
    match hwtcon_night(value == GRAYSCALE_8BIT_INVERTED) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => eprintln!("restore-fb-grayscale: {e}"),
        _ => {}
    }
}

impl Kobo {
    fn open() -> Result<Self> {
        install_signal_handlers();
        let t0 = Instant::now();
        let display = Display::open(|st| {
            let id = st.device_id;
            super::set_device_name(kobo_profiles::device_name(id));
            log::info!(
                "device id={id}, mtk={}, sunxi={}, tolino={}, color={}, {} bpp",
                st.is_mtk,
                st.is_sunxi,
                st.is_tolino,
                st.has_color_panel,
                st.bpp,
            );
            if let Some(reason) = kobo_profiles::refusal(id, st.is_sunxi) {
                return Err(reason);
            }
            // SAFETY: FBInk is initialised, so its rotation map is set.
            let upright = unsafe { fb::fbink_rota_canonical_to_native(CANONICAL_UPRIGHT) };
            let profile = kobo_profiles::lookup(id);
            Ok(Setup {
                rotate: Some(upright),
                bpp: Some(if st.has_color_panel { 32 } else { 8 }),
                column: kobo_profiles::column(id, st.is_mtk),
                unreliable_wait_for: profile.map_or(st.unreliable_wait_for, |p| p.unreliable_wait_for),
                eclipse_needs_32bpp: kobo_profiles::eclipse_needs_32bpp(id),
            })
        })?;
        let id = display.session.device_id;
        let profile = kobo_profiles::lookup(id);
        let caps = display.caps();
        let model = DeviceModel {
            // Where the driver sends GLKW16 FULL anyway, the setting has nothing to change.
            eclipse_waveforms: caps.has_eclipse_wfm && caps.column != (Column::Kobo { full_reagl: true }),
            ..kobo_profiles::model(id, &display.name)
        };
        let profile_line = match profile {
            Some(p) => format!(
                "model: {} ({}), family {:?}, unreliable wait-for: {}, columns: {:?}",
                model.name,
                if p.tested { "tested" } else { "untested" },
                p.family,
                p.unreliable_wait_for,
                caps.column,
            ),
            None => format!("model: not in the profile table, {} (untested), {:?}", model.name, caps.column),
        };
        let color = if display.session.has_color_panel && display.session.bpp == 32 {
            crate::gfx::ColorMode::Color32
        } else {
            crate::gfx::ColorMode::Gray8
        };
        let info = DeviceInfo {
            name: display.name.clone(),
            width: display.width,
            height: display.height,
            dpi: display.dpi,
            color,
        };
        let wake_fd = new_wake_fd()?;
        log::debug!("startup stage: kobo open display_us={}", t0.elapsed().as_micros());
        let mapping = Mapping {
            width: display.width,
            height: display.height,
            swap_axes: display.touch_swap_axes,
            mirror_x: display.touch_mirror_x,
            mirror_y: display.touch_mirror_y,
            // `set_orientation` applies the settings' orientation.
            orientation: Orientation::Portrait,
            cold_spots: &[],
        };
        let (touch, keys) = input::open_kobo(mapping, profile.map(|p| p.touch), profile.and_then(|p| p.gyro))?;
        log::debug!("startup stage: kobo open input_us={}", t0.elapsed().as_micros());
        Ok(Self {
            info,
            model,
            profile_line,
            display,
            wake_fd,
            touch,
            keys,
            gate: Gate::default(),
            auto_rotate: false,
            queue: VecDeque::new(),
        })
    }
}

impl Platform for Kobo {
    fn waker(&self) -> Waker {
        fd_waker(self.wake_fd.clone())
    }

    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn model(&self) -> DeviceModel {
        self.model.clone()
    }

    fn session_details(&self) -> Vec<String> {
        let s = &self.display.session;
        let keys = self.keys.iter().map(KeySource::summary).collect::<Vec<_>>();
        vec![
            format!("fbink: {}", s.fbink_version),
            format!("device: {} ({}, {}, id={})", s.device_name, s.codename, s.platform, s.device_id),
            self.profile_line.clone(),
            format!(
                "display: view {}x{}+{}+{}, screen {}x{}, stride {}, {} bpp (found {}), pxfmt={}, color={}, eclipse={}, {} dpi, mtk={}, inverted={}, rotate found={}, dark rendering={:?}, dark={:?}",
                s.view_width,
                s.view_height,
                s.view_hori_origin,
                s.view_vert_origin,
                s.screen_width,
                s.screen_height,
                s.stride,
                s.bpp,
                self.display.bpp_found(),
                s.pixel_format,
                s.has_color_panel,
                self.display.caps().has_eclipse_wfm,
                s.dpi,
                s.is_mtk,
                s.inverted,
                self.display.rotate_found(),
                self.display.rendering(),
                self.display.dark_refresh(),
            ),
            format!("touch: {}", self.touch.summary()),
            format!("page buttons and gyro: {}", if keys.is_empty() { "none".into() } else { keys.join("; ") }),
        ]
    }

    fn set_orientation(&mut self, orientation: Orientation) -> Result<()> {
        self.display.orientation = orientation;
        self.touch.set_orientation(orientation);
        (self.info.width, self.info.height) = orientation.screen_size(self.display.width, self.display.height);
        // Touches and button presses already queued were mapped for the old
        // orientation.
        self.queue.retain(|e| !matches!(e, Event::Touch(_) | Event::Key { .. }));
        Ok(())
    }

    fn set_auto_rotate(&mut self, on: bool) {
        self.auto_rotate = on;
        for source in &mut self.keys {
            source.rotate = on;
        }
        // The gyro reports only turns, so switching on applies the last one.
        if let Some(held) = self.held_orientation().filter(|_| on) {
            self.queue.push_back(Event::Turned(held));
        }
    }

    fn held_orientation(&mut self) -> Option<Orientation> {
        self.keys.iter().find_map(|source| source.held)
    }

    fn set_dark_refresh(&mut self, dark: super::DarkRefresh) {
        self.display.set_dark_refresh(dark);
    }

    fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>> {
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            if take_quit() {
                return Ok(Some(Event::Quit));
            }
            if let Some(e) = self.queue.pop_front() {
                return Ok(Some(e));
            }
            let wake = self.wake_fd.as_raw_fd();
            let mut fds: Vec<_> =
                [self.touch.fd(), wake].into_iter().chain(self.keys.iter().map(KeySource::fd)).collect();
            let Some((rc, pfds)) = poll_fds(&mut fds, wait_ms(deadline))? else {
                continue; // a signal; QUIT is checked at the top
            };
            if rc > 0 {
                if pfds[1].revents & libc::POLLIN != 0 {
                    drain_wake(wake);
                    return Ok(Some(Event::Background));
                }
                if pfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                    bail!("the touchscreen stopped working (poll flags {:#x})", pfds[0].revents);
                }
                self.touch.read(&mut self.queue)?;
                // Backwards, so dropping a device doesn't shift the ones left.
                for i in (0..self.keys.len()).rev() {
                    if pfds[2 + i].revents == 0 {
                        continue;
                    }
                    let source = &mut self.keys[i];
                    if let Err(e) = source.read(self.display.orientation, &mut self.gate, &mut self.queue) {
                        log::warn!("{}: {e:#}; no longer read", source.label());
                        self.keys.remove(i);
                    }
                }
            }
            if self.queue.is_empty() && deadline.is_some_and(|d| Instant::now() >= d) {
                return Ok(None);
            }
        }
    }

    fn present(&mut self, canvas: &Canvas, updates: &[Update]) -> Result<()> {
        self.display.present(canvas, updates)
    }

    fn wait_for_complete(&mut self) -> Result<()> {
        self.display.wait_for_complete();
        Ok(())
    }

    fn check_frame(&mut self, canvas: &Canvas) -> Option<FrameCheck> {
        Some(self.display.check_frame(canvas))
    }

    fn failed_refreshes(&self) -> u32 {
        self.display.failed_refreshes
    }
}
