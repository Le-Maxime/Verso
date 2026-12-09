//! Touches on the drawer, and the [`DrawerEvent`]s they ask for.

use super::*;

impl TopDrawer {
    pub fn on_gesture(&mut self, g: &Gesture) -> Option<DrawerEvent> {
        if let Gesture::Down(p) = *g {
            self.outside = !self.layout.panel.contains(p);
            self.press_net = Some(self.net.clone());
        }
        // A slider owns a drag that started on it, wherever it ends (a vertical
        // swipe across it isn't a drag: that closes the drawer). Their touch
        // areas can overlap a little: light takes the touch first.
        let mut moved = false;
        if let Some(s) = &mut self.light {
            moved |= s.on_gesture(g).is_some();
        }
        if !self.light.as_ref().is_some_and(Slider::is_dragging)
            && let Some(s) = &mut self.warmth
        {
            moved |= s.on_gesture(g).is_some();
        }
        if moved {
            return Some(DrawerEvent::Light(Frontlight {
                brightness: self.light.as_ref().map_or(0, |s| s.value as u8),
                warmth: self.warmth.as_ref().map(|s| s.value as u8),
            }));
        }
        if self.light.as_ref().is_some_and(Slider::is_dragging) || self.warmth.as_ref().is_some_and(Slider::is_dragging)
        {
            return None;
        }
        if self.outside {
            return matches!(g, Gesture::Tap(_) | Gesture::Swipe { dir: Direction::Up, .. })
                .then_some(DrawerEvent::Close);
        }
        if matches!(g, Gesture::Swipe { dir: Direction::Up, .. }) {
            return Some(DrawerEvent::Close);
        }
        if let Some(back) = &mut self.back
            && back.on_gesture(g)
        {
            return Some(DrawerEvent::CloseBook);
        }
        if let Some(search) = &mut self.search
            && search.on_gesture(g)
        {
            return Some(DrawerEvent::Search);
        }
        if self.rotation_open {
            if self.rotation.back.on_gesture(g) {
                self.rotation_open = false;
                self.layout.show_rotation(false, self.screen);
                return None;
            }
            if let Some((modes, _)) = &mut self.rotation.auto
                && let Some(i) = modes.on_gesture(g)
            {
                let mode = AutoRotate::ALL[i];
                self.auto_rotate = Some(mode);
                return Some(DrawerEvent::AutoRotate(mode));
            }
            return self.rotation.picker.on_gesture(g).map(DrawerEvent::Orientation);
        }
        let mut tapped = None;
        let mut held = None;
        for (i, (tile, press)) in self.tiles.iter_mut().enumerate() {
            let area = self.layout.tiles.get(i).copied().unwrap_or_default();
            match press.on_gesture(g, area) {
                Some(PressEvent::Tap) => tapped = Some(*tile),
                // Only Screenshot has a hold. Its `LongPressEnd` does nothing:
                // the hold already acted (and closed the drawer).
                Some(PressEvent::LongPress) if *tile == Tile::Screenshot => held = Some(DrawerEvent::ScreenshotNow),
                Some(PressEvent::LongPress | PressEvent::LongPressEnd) | None => {}
            }
        }
        if held.is_some() {
            return held;
        }
        self.activate(tapped?)
    }

    fn activate(&mut self, tile: Tile) -> Option<DrawerEvent> {
        let net = &self.press_net.take().unwrap_or_else(|| self.net.clone());
        match tile {
            Tile::Wifi if net.wifi_pending.is_some() => None,
            Tile::Wifi => match net.wifi {
                // Automatic mode: take the manual hold, or drop it (back to Auto).
                Some(_) if net.wifi_auto => Some(DrawerEvent::Wifi(!net.wifi_manual)),
                Some(on) => Some(DrawerEvent::Wifi(!on)),
                None if net.probing => None,
                None => Some(DrawerEvent::Probe),
            },
            Tile::Bluetooth => match net.bluetooth_pending {
                Some(true) => None,
                Some(false) => Some(DrawerEvent::Bluetooth(true)),
                None => net.bluetooth.map(|on| DrawerEvent::Bluetooth(!on)),
            },
            Tile::Ssh if net.ssh_pending.is_some() => None,
            Tile::Ssh if !net.ssh.running && net.ssh.unavailable.is_some() => None,
            Tile::Ssh => Some(DrawerEvent::Ssh(!net.ssh.running)),
            Tile::DarkMode => Some(DrawerEvent::DarkMode(!self.dark)),
            Tile::Orientation => {
                self.rotation_open = true;
                self.layout.show_rotation(true, self.screen);
                None
            }
            Tile::Refresh => Some(DrawerEvent::Refresh),
            Tile::Transfer => Some(DrawerEvent::Transfer),
            Tile::Settings => Some(DrawerEvent::Settings),
            Tile::Sleep => Some(DrawerEvent::Sleep),
            Tile::Exit => Some(DrawerEvent::Exit),
            Tile::Report => Some(DrawerEvent::Report),
            Tile::About => Some(DrawerEvent::About),
            Tile::PageAnimation => {
                let on = !self.page_animation?;
                self.page_animation = Some(on);
                Some(DrawerEvent::PageAnimation(on))
            }
            Tile::SwapPageButtons => {
                let on = !self.swap_page_buttons?;
                self.swap_page_buttons = Some(on);
                Some(DrawerEvent::SwapPageButtons(on))
            }
            Tile::Sync => Some(DrawerEvent::Sync),
            Tile::Screenshot => Some(DrawerEvent::Screenshot),
        }
    }
}
