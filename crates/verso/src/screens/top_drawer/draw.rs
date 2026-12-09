//! Drawing the drawer, and how each tile looks and reads.

use crate::i18n::{self, tr};

use super::*;

/// Sub-labels on an "on" (black) tile.
const ON_SUB: u8 = 0xdd;

impl TopDrawer {
    /// The look and labels of a tile. Transfer uses concise labels when tiles
    /// are narrow.
    pub fn tile_view(&self, tile: Tile) -> (TileState, Icon, &'static str, Cow<'static, str>) {
        let narrow = self.tiles.len() >= 6;
        match tile {
            Tile::Wifi => {
                let (state, sub) = match (self.net.wifi_pending, self.net.wifi) {
                    (Some(true), _) => (TileState::Pending, tr("Turning on…")),
                    (Some(false), _) => (TileState::Pending, tr("Turning off…")),
                    // Automatic mode: "On" only for the reader's own hold.
                    (None, Some(true)) if self.net.wifi_auto && !self.net.wifi_manual => (TileState::On, tr("Auto")),
                    (None, Some(true)) => (TileState::On, tr("On")),
                    (None, Some(false)) if self.net.wifi_auto => (TileState::Off, tr("Auto")),
                    (None, Some(false)) => (TileState::Off, tr("Off")),
                    (None, None) if self.net.probing => (TileState::Off, tr("Checking…")),
                    (None, None) => (TileState::Off, tr("Unknown")),
                };
                (state, tile.icon(), "Wi-Fi", sub.into())
            }
            Tile::Bluetooth => {
                let (state, sub) = match (self.net.bluetooth_pending, self.net.bluetooth) {
                    (Some(true), _) => (TileState::Pending, tr("Turning on…")),
                    (None, Some(true)) => (TileState::On, tr("On")),
                    // Turning off shows as off at once: the firmware can take
                    // 20 s over it, and a failure turns the tile back on.
                    (Some(false), _) | (None, _) => (TileState::Off, tr("Off")),
                };
                (state, tile.icon(), "Bluetooth", sub.into())
            }
            Tile::Ssh => {
                let (state, sub) = match self.net.ssh_pending {
                    Some(true) => (TileState::Pending, tr("Starting…").into()),
                    Some(false) => (TileState::Pending, tr("Stopping…").into()),
                    None if self.net.ssh.running => (TileState::On, format!("{} · :{}", tr("On"), ssh::PORT).into()),
                    None if self.net.ssh.unavailable.is_some() => (TileState::Off, tr("Unavailable").into()),
                    None => (TileState::Off, tr("Off").into()),
                };
                (state, tile.icon(), "SSH", sub)
            }
            Tile::DarkMode => {
                let (state, sub) = if self.dark { (TileState::On, tr("On")) } else { (TileState::Off, tr("Off")) };
                (state, tile.icon(), tr("Dark mode"), sub.into())
            }
            Tile::Orientation => {
                let icon = if self.orientation.is_landscape() { Icon::Landscape } else { Icon::Portrait };
                let (state, sub) = match self.auto_rotate {
                    Some(AutoRotate::Off) => (TileState::Off, tr("Locked")),
                    Some(AutoRotate::All) => (TileState::On, tr("Auto")),
                    Some(mode) => (TileState::On, mode.label()),
                    None => (TileState::Off, orientation_name(self.orientation, false)),
                };
                (state, icon, tr("Orientation"), sub.into())
            }
            Tile::Refresh => (TileState::Off, tile.icon(), tr("Refresh"), tr("Clear screen").into()),
            Tile::Transfer if narrow => (TileState::Off, tile.icon(), tr("Transfer"), tr("Web app").into()),
            Tile::Transfer => (TileState::Off, tile.icon(), tr("Wi-Fi transfer"), tr("Books & files").into()),
            Tile::Settings => (TileState::Off, tile.icon(), tr("Settings"), tr("All options").into()),
            Tile::Sleep => (TileState::Off, tile.icon(), tr("Sleep"), tr("Now").into()),
            Tile::Exit => {
                let dev = crate::platform::device_name();
                let sub = if i18n::is_ru() { format!("В {dev}") } else { format!("To {dev}") };
                (TileState::Off, tile.icon(), tr("Exit"), sub.into())
            }
            Tile::Report => (TileState::Off, tile.icon(), tr("Report"), tr("Problem report").into()),
            Tile::About => (TileState::Off, tile.icon(), tr("About"), tr("RAM & CPU").into()),
            Tile::PageAnimation => {
                let (state, sub) = if self.page_animation == Some(true) {
                    (TileState::On, tr("On"))
                } else {
                    (TileState::Off, tr("Off"))
                };
                (state, tile.icon(), tr("Animation"), sub.into())
            }
            Tile::SwapPageButtons => {
                let (state, sub) = if self.swap_page_buttons == Some(true) {
                    (TileState::On, tr("On"))
                } else {
                    (TileState::Off, tr("Off"))
                };
                (state, tile.icon(), tr("Swap keys"), sub.into())
            }
            Tile::Sync => (TileState::Off, tile.icon(), tr("Sync"), tr("Now").into()),
            // What a tap does, as every other tile's sub-label says what its
            // tap does; a tap explains itself in the toast it raises.
            Tile::Screenshot => {
                let secs = super::SCREENSHOT_DELAY.as_secs();
                let sub =
                    if crate::i18n::is_ru() { format!("Через {secs} с.") } else { format!("In {secs} seconds") };
                (TileState::Off, tile.icon(), tr("Screenshot"), sub.into())
            }
        }
    }

    pub fn draw(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let r = self.layout.panel;
        // Like a bottom sheet turned over: the top edge is off screen, and
        // the side borders just past the screen edges, so only the two
        // bottom corners show, rounded.
        let extra = t.radius_sheet as i32 * 2;
        let shape = Rect::new(r.x - t.border, r.y - extra, r.w + 2 * t.border, r.h + extra);
        cx.canvas.fill_rounded_rect(shape, t.radius_sheet, PAPER);
        cx.canvas.stroke_rounded_rect(shape, t.radius_sheet, t.border as f32, INK);
        self.draw_status(cx);
        for &y in &self.layout.dividers {
            cx.fill(Rect::new(self.layout.status.x, y, self.layout.status.w, t.hairline), LINE);
        }
        self.draw_sliders(cx);
        if self.rotation_open {
            self.draw_rotation(cx);
        } else {
            for i in 0..self.tiles.len() {
                self.draw_tile(cx, i);
            }
        }
        let h = self.layout.handle;
        cx.canvas.fill_rounded_rect(h, h.h as f32 / 2.0, LINE);
    }

    fn draw_status(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let s = self.layout.status;
        if let Some(book) = &self.book {
            if let Some(back) = &self.back {
                back.draw(cx);
            }
            if let Some(search) = &self.search {
                search.draw(cx);
            }
            let right = cx.battery_indicator_right(s.right(), s.y, s.h).map_or(s.right(), |x| x - t.mm(2.2));
            let search_right = self.search_slot.right();
            if !self.book_narrow(t)
                && let Some(clock) = &self.clock
            {
                let clock_x = search_right + t.mm(0.5);
                if right > clock_x {
                    cx.line(clock, t.small.gray(INK2), Rect::new(clock_x, s.y, right - clock_x, s.h), HAlign::Right);
                }
            }
            let title_x = self.screen.x + t.margin + t.target - t.mm(1.0);
            let title_right = self.search_slot.x - t.mm(1.0);
            if title_right > title_x {
                cx.line(&book.title, t.button, Rect::new(title_x, s.y, title_right - title_x, s.h), HAlign::Left);
            }
            if let (Some(note_rect), Some(note)) = (self.layout.ssh_note, self.net_note()) {
                cx.line(&format!("SSH · {note}"), t.caption.gray(INK2), note_rect, HAlign::Left);
            }
            return;
        }
        let right = cx.battery_indicator_right(s.right(), s.y, s.h).map_or(s.right(), |x| x - t.mm(3.0));
        let mut x = s.x;
        if let Some(clock) = &self.clock {
            let style = t.heading;
            cx.line(clock, style, Rect::new(x, s.y, (right - x).max(0), s.h), HAlign::Left);
            x += cx.text.width(clock, style).ceil() as i32 + t.mm(2.4);
        }
        if let Some(net) = self.net_note()
            && x < right
        {
            cx.line(&net, t.caption.gray(INK2), Rect::new(x, s.y, right - x, s.h), HAlign::Left);
        }
    }

    /// The SSH address beside the clock, while the server runs.
    pub(super) fn net_note(&self) -> Option<String> {
        let ssh = &self.net.ssh;
        if !ssh.running {
            return None;
        }
        Some(match (&ssh.hostname, &ssh.address) {
            (Some(host), Some(ip)) => format!("{host}.local · {ip}"),
            (None, Some(ip)) => ip.clone(),
            _ if self.net.wifi == Some(false) => tr("Wi-Fi is off").to_owned(),
            _ => tr("Waiting for Wi-Fi…").to_owned(),
        })
    }

    fn draw_sliders(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let wide = self.screen.w > self.screen.h;
        let rows = [(Icon::Sun, tr("Light"), &self.light), (Icon::Flame, tr("Warmth"), &self.warmth)];
        for ((icon, label, slider), row) in rows.into_iter().zip(&self.layout.sliders) {
            let Some(slider) = slider else { continue };
            let parts = row_parts(t, *row, wide);
            cx.icon(icon, parts.icon, t.mm(3.7), INK);
            cx.line(label, t.body, parts.label, HAlign::Left);
            slider.draw(cx);
            let value = format!("{}", slider.value.round() as i32);
            cx.line(&value, t.small.weight(Weight::SemiBold).gray(INK2), parts.value, HAlign::Right);
        }
    }

    fn draw_rotation(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let r = &self.rotation;
        r.back.draw(cx);
        cx.line(tr("Rotation"), t.button, r.title, HAlign::Left);
        let style = t.small.gray(INK2);
        let hint = rotation_picker::hint();
        let h = cx.text.measure(hint, style, Some(r.hint.w as f32)).1.ceil() as i32;
        cx.paragraph(hint, style, Rect { h, ..r.hint }, HAlign::Left);
        r.picker.draw(cx);
        if let Some((modes, label)) = &r.auto {
            cx.line(rotation_picker::auto(), t.body, *label, HAlign::Left);
            modes.draw(cx);
        }
    }

    fn draw_tile(&self, cx: &mut DrawCx, i: usize) {
        let t = cx.theme;
        let (tile, press) = &self.tiles[i];
        let Some(&rect) = self.layout.tiles.get(i) else { return };
        let (state, icon, mut title, mut sub) = self.tile_view(*tile);
        let pressed = press.is_down() && state != TileState::Pending;
        // Pressed tiles invert, like buttons.
        let dark = (state == TileState::On) != pressed;
        let (fill, ink, sub_gray) = match state {
            TileState::Pending => (FILL, INK, INK2),
            _ if dark => (INK_FILL, PAPER, ON_SUB),
            _ => (PAPER, INK, INK2),
        };
        cx.canvas.fill_rounded_rect(rect, t.radius, fill);
        if state == TileState::Pending {
            cx.canvas.stroke_dashed_rounded_rect(rect, t.radius, t.border as f32, t.mm(1.2) as f32, INK2);
        } else {
            cx.canvas.stroke_rounded_rect(rect, t.radius, t.border as f32, INK);
        }
        let title_style = t.small.weight(Weight::SemiBold).gray(ink);
        let sub_style = t.caption.gray(sub_gray);
        let inner = rect.w - 2 * t.mm(1.2);
        if *tile == Tile::Transfer && cx.text.width(title, title_style) > inner as f32 {
            (title, sub) = (tr("Transfer"), tr("Web app").into());
        }
        if *tile == Tile::Report && cx.text.width(&sub, sub_style) > inner as f32 {
            sub = tr("Problems").into();
        }
        if *tile == Tile::Orientation && self.auto_rotate.is_none() && cx.text.width(&sub, sub_style) > inner as f32 {
            sub = orientation_name(self.orientation, true).into();
        }
        let icon_size = t.mm(3.9);
        let gap = t.mm(0.7);
        let title_h = title_style.line_height().ceil() as i32;
        let sub_h = sub_style.line_height().ceil() as i32;
        let total = icon_size + gap + title_h + sub_h;
        let mut y = rect.y + (rect.h - total) / 2;
        let x = rect.x + t.mm(1.2);
        cx.icon(icon, Rect::new(rect.x, y, rect.w, icon_size), icon_size, ink);
        y += icon_size + gap;
        cx.line(title, title_style, Rect::new(x, y, inner, title_h), HAlign::Center);
        y += title_h;
        cx.line(&sub, sub_style, Rect::new(x, y, inner, sub_h), HAlign::Center);
        if pressed {
            cx.hint(rect, RefreshMode::Fast);
        }
    }
}

/// The Orientation tile's subtitle; `short` for narrow tiles (6" portrait).
pub(super) fn orientation_name(o: Orientation, short: bool) -> &'static str {
    match o {
        Orientation::Portrait => tr("Portrait"),
        Orientation::Landscape => tr("Landscape"),
        Orientation::PortraitFlipped if short => tr("Flipped"),
        Orientation::PortraitFlipped => tr("Upside down"),
        Orientation::LandscapeFlipped if short => tr("Left"),
        Orientation::LandscapeFlipped => tr("Landscape left"),
    }
}
