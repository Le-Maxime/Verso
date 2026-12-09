//! The tiles: their names, pictures, and which of the saved ones a device
//! shows.

use super::*;

impl TileSupport {
    /// Whether this device shows `tile`.
    pub fn has(self, tile: Tile) -> bool {
        match tile {
            Tile::Bluetooth => self.bluetooth,
            Tile::PageAnimation => self.page_animation,
            Tile::SwapPageButtons => self.page_buttons,
            Tile::Sync => self.sync,
            _ => true,
        }
    }
}

/// The saved tiles (`Settings::drawer_tiles`) the drawer shows, in order:
/// those the device can't show left out. A saved list can hold more than
/// fit when it has tiles only some Kindles show (`store::fix_drawer_tiles`):
/// the last ones before Settings give way.
pub fn shown_tiles(saved: &[Tile], support: TileSupport) -> Vec<Tile> {
    let mut shown: Vec<Tile> = saved.iter().copied().filter(|&k| support.has(k)).collect();
    if shown.len() > MAX_DRAWER_TILES {
        shown.drain(MAX_DRAWER_TILES - 1..shown.len() - 1);
    }
    shown
}

impl Tile {
    /// Every tile, in the order the Top Drawer editor lists those not shown.
    pub const ALL: [Tile; 16] = [
        Tile::Wifi,
        Tile::Bluetooth,
        Tile::Ssh,
        Tile::DarkMode,
        Tile::Orientation,
        Tile::Refresh,
        Tile::PageAnimation,
        Tile::SwapPageButtons,
        Tile::Sync,
        Tile::Screenshot,
        Tile::Transfer,
        Tile::Sleep,
        Tile::Exit,
        Tile::Report,
        Tile::About,
        Tile::Settings,
    ];

    /// Its name in the Top Drawer editor.
    pub fn name(self) -> &'static str {
        match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Bluetooth => "Bluetooth",
            Tile::Ssh => "SSH",
            Tile::DarkMode => crate::i18n::tr("Dark mode"),
            Tile::Orientation => crate::i18n::tr("Orientation"),
            Tile::Refresh => crate::i18n::tr("Refresh"),
            Tile::Transfer => crate::i18n::tr("Wi-Fi transfer"),
            Tile::Settings => crate::i18n::tr("Settings"),
            Tile::Sleep => crate::i18n::tr("Sleep"),
            Tile::Exit => crate::i18n::tr("Exit"),
            Tile::Report => crate::i18n::tr("Report"),
            Tile::PageAnimation => crate::i18n::tr("Page turn animation"),
            Tile::SwapPageButtons => crate::i18n::tr("Swap page buttons"),
            Tile::Sync => crate::i18n::tr("Progress sync"),
            Tile::Screenshot => crate::i18n::tr("Screenshot"),
            Tile::About => crate::i18n::tr("About"),
        }
    }

    /// Its picture (Orientation's turns with the screen in the drawer).
    pub fn icon(self) -> Icon {
        match self {
            Tile::Wifi => Icon::Wifi,
            Tile::Bluetooth => Icon::Bluetooth,
            Tile::Ssh => Icon::Terminal,
            Tile::DarkMode => Icon::Moon,
            Tile::Orientation => Icon::Portrait,
            Tile::Refresh => Icon::Refresh,
            Tile::Transfer => Icon::Transfer,
            Tile::Settings => Icon::Settings,
            Tile::Sleep => Icon::Power,
            Tile::Exit => Icon::Exit,
            Tile::Report => Icon::Report,
            Tile::PageAnimation => Icon::BookOpen,
            Tile::SwapPageButtons => Icon::Sort,
            Tile::Sync => Icon::Sync,
            Tile::Screenshot => Icon::Camera,
            Tile::About => Icon::Info,
        }
    }
}
