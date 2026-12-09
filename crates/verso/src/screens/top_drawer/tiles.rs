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
    pub fn name(self) -> String {
        let name = match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Bluetooth => "Bluetooth",
            Tile::Ssh => "SSH",
            Tile::DarkMode => "Dark mode",
            Tile::Orientation => "Orientation",
            Tile::Refresh => "Refresh",
            Tile::Transfer => "Wi-Fi transfer",
            Tile::Settings => "Settings",
            Tile::Sleep => "Sleep",
            Tile::Exit => "Exit",
            Tile::Report => "Report",
            Tile::PageAnimation => "Page turn animation",
            Tile::SwapPageButtons => "Swap page buttons",
            Tile::Sync => "Progress sync",
            Tile::Screenshot => "Screenshot",
            Tile::About => "About",
        };
        name.into()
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
