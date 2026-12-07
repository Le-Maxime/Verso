//! The e-ink display, through FBInk.
//!
//! We write pixels straight into the memory-mapped framebuffer, then ask FBInk
//! to refresh just that rectangle with the waveform matching the refresh intent.
//!
//! Dark mode's rendering is the panel's (`DarkRendering::for_panel`, chosen
//! at open). Under driver night mode the display owns the driver's grayscale
//! flag for the session (`GrayscaleFlag`) and draws dark frames with light
//! waveforms while night mode isn't engaged.
//!
//! A page turn can swipe across the panel on MediaTek Kindles
//! (`waveform::Swipe`): FBInk's `is_animated` on one refresh, in the
//! direction last set with `fbink_mtk_set_swipe_data`. A dark frame under
//! driver night mode swipes too, sent directly as KOReader sends it
//! (`send_night_swipe`), since FBInk forces AUTO + partial on animated refreshes.
//!
//! Verso turns its frames in software on top of one framebuffer rotation,
//! the session's upright one: what the backend's `Setup` asks for (the
//! Kindle model's `Profile::upright`, a Kobo's canonical upright), else the
//! value found at open (0 on some Kindles, 3 on others). A Kobo also gets the
//! bit depth it asks for (8 bpp, 32 on color panels). A wake puts the
//! rotation back if someone else turned it meanwhile, and exit hands back the
//! rotation and depth found. Until it has, marker files in `/tmp` hold them
//! for the launcher (`--restore-fb-rotate`, `--restore-fb-bpp`).
//!
//! Kobo's rules: the waveform column (`waveform::Column::Kobo`), regions
//! aligned to 16 px on MediaTek, a short sleep instead of the wait-for ioctl
//! on models where it times out for no reason, and driver night mode through
//! the global `/proc/hwtcon/cmd` switch.

use std::ffi::{CStr, CString};

use anyhow::{Result, bail};
use fbink_sys as fb;

use crate::gfx::Canvas;
use crate::platform::flash::FlashFence;
use crate::platform::framebuffer::{Format, Layout, Writer};
use crate::platform::waveform::{
    Column, DarkRefresh, DarkRendering, GRAYSCALE_8BIT, GRAYSCALE_8BIT_INVERTED, GrayscaleFlag, KOBO_MTK_ALIGN,
    PanelCaps, Swipe, SwipeDir, align_region, plan_refresh,
};
use crate::platform::{FrameCheck, Orientation, RefreshMode, TurnDirection, Unsupported, Update};

/// Strips a page turn's swipe takes, as in Amazon's reader (FBInk's note on
/// `fbink_mtk_set_swipe_data`).
const SWIPE_STEPS: u8 = 12;

/// `struct mxcfb_update_data_mtk` (`third_party/FBInk/eink/mtk-kindle.h`).
#[repr(C)]
#[derive(Default)]
struct MtkUpdate {
    region: [u32; 4],
    waveform_mode: u32,
    update_mode: u32,
    update_marker: u32,
    temp: i32,
    flags: u32,
    dither_mode: i32,
    quant_bit: i32,
    alt_buffer_data: [u32; 7],
    swipe_data: [u32; 2],
    hist_bw_waveform_mode: u32,
    hist_gray_waveform_mode: u32,
    ts_pxp: u32,
    ts_epdc: u32,
}
const _: () = assert!(std::mem::size_of::<MtkUpdate>() == 96);
/// `MXCFB_SEND_UPDATE_MTK`: `_IOW('F', 0x2E, struct mxcfb_update_data_mtk)`.
const MXCFB_SEND_UPDATE_MTK: u32 = 0x4060_462e;
const MTK_EPDC_FLAG_ENABLE_SWIPE: u32 = 0x1_0000;
const MTK_WAVEFORM_MODE_GLKW16: u32 = 9;
const UPDATE_MODE_FULL: u32 = 1;
const TEMP_USE_AMBIENT: i32 = 0x1000;

fn swipe_index(dir: SwipeDir) -> fb::MTK_SWIPE_DIRECTION_INDEX_T {
    match dir {
        SwipeDir::Down => fb::MTK_SWIPE_DIRECTION_INDEX_E_MTK_SWIPE_DIR_DOWN,
        SwipeDir::Up => fb::MTK_SWIPE_DIRECTION_INDEX_E_MTK_SWIPE_DIR_UP,
        SwipeDir::Left => fb::MTK_SWIPE_DIRECTION_INDEX_E_MTK_SWIPE_DIR_LEFT,
        SwipeDir::Right => fb::MTK_SWIPE_DIRECTION_INDEX_E_MTK_SWIPE_DIR_RIGHT,
    }
}

/// What the backend wants of the framebuffer, decided from FBInk's state
/// before anything is drawn.
pub struct Setup {
    /// The native rotation to draw at, if not the one found.
    pub rotate: Option<u32>,
    /// The bit depth to draw at, if not the one found.
    pub bpp: Option<u32>,
    pub column: Column,
    /// `MXCFB_WAIT_FOR_UPDATE_COMPLETE` can time out for no reason: sleep
    /// instead of waiting.
    pub unreliable_wait_for: bool,
    /// The eclipse waveforms break below 32 bpp (the Elipsa 2E).
    pub eclipse_needs_32bpp: bool,
}

impl Setup {
    /// A Kindle: its rotation, if the model has one, and nothing else.
    pub fn kindle(upright: Option<u32>) -> Self {
        Self {
            rotate: upright,
            bpp: None,
            column: Column::Kindle,
            unreliable_wait_for: false,
            eclipse_needs_32bpp: false,
        }
    }
}

/// What `fbink_set_fb_info` takes for "leave it as it is".
fn or_keep_rotate(rotate: Option<u32>) -> u32 {
    rotate.unwrap_or(KEEP_CURRENT_ROTATE)
}

fn or_keep_bpp(bpp: Option<u32>) -> u8 {
    bpp.map_or(KEEP_CURRENT_BITDEPTH, |b| b as u8)
}

/// How long a wait for a refresh is replaced by on models whose wait-for
/// ioctl is unreliable: KOReader's `stub_mxc_wait_for_update_complete`.
const UNRELIABLE_WAIT: std::time::Duration = std::time::Duration::from_micros(2500);
/// Warn when `fbink_wait_for_complete` blocks at least this long.
const SLOW_WAIT_WARN: std::time::Duration = std::time::Duration::from_secs(1);

/// Calls `fbink_wait_for_complete` and warns if it takes 1 second or longer.
///
/// # Safety
/// `fd` must belong to an open FBInk session; `marker == 0` means the last
/// refresh FBInk sent.
unsafe fn wait_for_complete_logged(fd: i32, marker: u32, path: &str) -> i32 {
    let start = std::time::Instant::now();
    // SAFETY: the caller guarantees `fd` is an open FBInk fd.
    let rc = unsafe { fb::fbink_wait_for_complete(fd, marker) };
    let elapsed = start.elapsed();
    if elapsed >= SLOW_WAIT_WARN {
        log::warn!("fbink_wait_for_complete(marker={marker}) via {path} took {} ms (rc={rc})", elapsed.as_millis());
    }
    rc
}

/// Static display & FBInk facts logged in the startup session header.
pub struct DisplaySession {
    pub fbink_version: String,
    pub device_name: String,
    pub codename: String,
    pub platform: String,
    pub device_id: u16,
    pub view_width: u32,
    pub view_height: u32,
    pub view_hori_origin: u8,
    pub view_vert_origin: u8,
    pub screen_width: u32,
    pub screen_height: u32,
    pub stride: u32,
    pub bpp: u32,
    pub pixel_format: String,
    pub has_color_panel: bool,
    pub has_eclipse_wfm: bool,
    pub dpi: u32,
    pub is_mtk: bool,
    pub inverted: bool,
}

fn pixel_format_name(fmt: fb::FBINK_PXFMT_INDEX_T) -> String {
    match fmt {
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_UNKNOWN => "UNKNOWN".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_Y4 => "Y4".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_Y8 => "Y8".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_BGR565 => "BGR565".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_RGB565 => "RGB565".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_BGR24 => "BGR24".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_RGB24 => "RGB24".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_BGRA => "BGRA".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_RGBA => "RGBA".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_BGR32 => "BGR32".into(),
        fb::FBINK_PXFMT_INDEX_E_FBINK_PXFMT_RGB32 => "RGB32".into(),
        other => format!("PXFMT({other})"),
    }
}

pub struct Display {
    fd: i32,
    cfg: fb::FBInkConfig,
    fb: *mut u8,
    fb_len: usize,
    /// Pixel size, stride, viewport and inversion: how canvas pixels land
    /// in the mapping.
    writer: Writer,
    /// The panel's native (portrait) size.
    pub width: u32,
    pub height: u32,
    /// The app draws a landscape canvas that `present` turns onto the panel.
    pub orientation: Orientation,
    pub dpi: u32,
    pub name: String,
    pub session: DisplaySession,
    /// How to turn raw touch coordinates into screen coordinates.
    pub touch_swap_axes: bool,
    pub touch_mirror_x: bool,
    pub touch_mirror_y: bool,
    /// Tracks an unawaited flashing refresh so the next write or handoff waits for it.
    flash_fence: FlashFence,
    /// Dark-mode waveform settings (`Settings::dark_refresh`).
    dark_refresh: DarkRefresh,
    /// How dark mode draws on this panel (`DarkRendering::for_panel`).
    rendering: DarkRendering,
    /// The driver's grayscale flag, under `DarkRendering::DriverNight`.
    grayscale: Option<GrayscaleFlag>,
    /// The session's upright native rotation, which `writer` and the touch
    /// mapping assume.
    rotate: u32,
    /// The native rotation found at open, handed back at exit.
    launch_rotate: u32,
    /// The session's bit depth, and the one found at open, handed back at exit.
    bpp: u32,
    launch_bpp: u32,
    /// The panel's capabilities and waveform column.
    caps: PanelCaps,
    /// Refresh regions are grown to multiples of this many pixels.
    align: Option<i32>,
    /// Sleep briefly instead of waiting for a refresh (`Setup`).
    unreliable_wait_for: bool,
    /// The page turn animation (`Platform::set_next_swipe`).
    swipe: Swipe,
    /// Whether the last presented canvas was dark, for the log line when
    /// dark mode goes on or off.
    last_dark: Option<bool>,
    /// Refreshes FBInk refused, for the exit line.
    pub failed_refreshes: u32,
}

const KEEP_CURRENT_ROTATE: u32 = 1 << 7;
const KEEP_CURRENT_BITDEPTH: u8 = 1 << 7;
const KEEP_CURRENT_GRAYSCALE: u8 = 1 << 7;
const FB_GRAYSCALE_MARKER: &str = "verso-fb-grayscale";
/// Holds the native rotation found at launch while Verso has it turned, for
/// the launcher to put back (`--restore-fb-rotate`) if Verso dies first.
const FB_ROTATE_MARKER: &str = "verso-fb-rotate";
/// Holds the bit depth found at launch while Verso has changed it
/// (`--restore-fb-bpp`).
const FB_BPP_MARKER: &str = "verso-fb-bpp";
/// The MediaTek Kobo driver's global night mode switch.
const HWTCON_CMD: &str = "/proc/hwtcon/cmd";

fn marker_path(name: &str) -> std::path::PathBuf {
    let tmp = std::env::var_os("VERSO_TMP").map(std::path::PathBuf::from).unwrap_or_else(|| "/tmp".into());
    tmp.join(name)
}

fn grayscale_marker_path() -> std::path::PathBuf {
    marker_path(FB_GRAYSCALE_MARKER)
}

fn rotate_marker_path() -> std::path::PathBuf {
    marker_path(FB_ROTATE_MARKER)
}

fn bpp_marker_path() -> std::path::PathBuf {
    marker_path(FB_BPP_MARKER)
}

fn read_marker(path: &std::path::Path) -> Option<u32> {
    std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse().ok())
}

/// Turns the MediaTek Kobo driver's night mode on or off, as FBInk's
/// `kobo_mtk_invert_fb` does (the NUL included). The driver has no getter.
pub fn hwtcon_night(on: bool) -> std::io::Result<()> {
    use std::io::Write;
    let cmd: &[u8] = if on { b"night_mode 4\0" } else { b"night_mode 0\0" };
    std::fs::OpenOptions::new().write(true).open(HWTCON_CMD)?.write_all(cmd)
}

/// Sets the rotation and bit depth asked for (`None` keeps one) on an open
/// FBInk session.
///
/// # Safety
/// `fd` and `cfg` must belong to an initialised FBInk session.
unsafe fn set_mode(fd: i32, cfg: &fb::FBInkConfig, rotate: Option<u32>, bpp: Option<u32>) -> i32 {
    // SAFETY: the caller's.
    unsafe { fb::fbink_set_fb_info(fd, or_keep_rotate(rotate), or_keep_bpp(bpp), KEEP_CURRENT_GRAYSCALE, cfg) }
}

/// Hands back the rotation and depth found at launch that differ, and drops
/// the markers once they're back (or were never changed). The markers stay
/// when it fails, so the launcher tries too.
///
/// # Safety
/// As `set_mode`.
unsafe fn hand_back_mode(fd: i32, cfg: &fb::FBInkConfig, rotate: Option<u32>, bpp: Option<u32>) {
    if rotate.is_some() || bpp.is_some() {
        // SAFETY: the caller's.
        let rc = unsafe { set_mode(fd, cfg, rotate, bpp) };
        if rc < 0 {
            log::warn!("couldn't hand back framebuffer rotation {rotate:?}, depth {bpp:?}: {rc}");
            return;
        }
    }
    let _ = std::fs::remove_file(rotate_marker_path());
    let _ = std::fs::remove_file(bpp_marker_path());
}

impl Display {
    /// `setup` says what the backend wants of this device's framebuffer,
    /// or why Verso refuses to run on it (shown on screen, then
    /// `Unsupported`).
    pub fn open(setup: impl FnOnce(&fb::FBInkState) -> std::result::Result<Setup, String>) -> Result<Self> {
        // SAFETY: plain FFI calls. FBInkConfig and FBInkState are C structs for
        // which all-zero is a valid (default) value, as FBInk documents.
        unsafe {
            let fd = fb::fbink_open();
            if fd < 0 {
                bail!("can't open the framebuffer");
            }
            let mut cfg: fb::FBInkConfig = std::mem::zeroed();
            cfg.is_quiet = true;
            // Don't let FBInk shift view_vert_origin to centre its bitmap text rows.
            cfg.no_viewport = true;
            if fb::fbink_init(fd, &cfg) < 0 {
                fb::fbink_close(fd);
                bail!("FBInk failed to initialise");
            }

            let mut st: fb::FBInkState = std::mem::zeroed();
            fb::fbink_get_state(&cfg, &mut st);
            let setup = match setup(&st) {
                Ok(setup) => setup,
                Err(reason) => {
                    print_refusal(fd, &reason);
                    fb::fbink_close(fd);
                    return Err(Unsupported(reason).into());
                }
            };
            // A color panel's refreshes use one CFA post-process; set once,
            // since nothing changes it. FBInk applies it to GCC16 and GLRC16
            // only. G2 is KOReader's default on Kobo.
            cfg.cfa_mode = match setup.column {
                Column::Kindle => fb::CFA_MODE_INDEX_E_CFA_DEFAULT,
                Column::Kobo { .. } => fb::CFA_MODE_INDEX_E_CFA_G2,
            };

            // Before anything reads the geometry: an Oasis launched while held
            // upside down is found turned, and would draw upside down all
            // session.
            let vinfo = var_info();
            let (found, found_bpp) = (vinfo.rotate, vinfo.bits_per_pixel);
            // Markers left by a Verso that died with the framebuffer changed:
            // their values are what the device's UI had, and the framebuffer
            // may be at ours now.
            let left_turned = read_marker(&rotate_marker_path());
            let left_bpp = read_marker(&bpp_marker_path());
            let launch_rotate = left_turned.unwrap_or(found);
            let launch_bpp = left_bpp.unwrap_or(found_bpp);
            let (mut rotate, mut bpp) = (found, found_bpp);
            let turn = setup.rotate.filter(|&r| r != found);
            let depth = setup.bpp.filter(|&b| b != found_bpp);
            if turn.is_some() || depth.is_some() {
                // Noted first: if Verso dies before handing them back, the launcher does.
                let notes = [
                    (turn.is_some() && left_turned.is_none(), rotate_marker_path(), launch_rotate),
                    (depth.is_some() && left_bpp.is_none(), bpp_marker_path(), launch_bpp),
                ];
                for (note, path, value) in &notes {
                    if *note && let Err(e) = std::fs::write(path, value.to_string()) {
                        log::warn!("couldn't note the framebuffer's {} for the launcher: {e}", path.display());
                    }
                }
                let rc = set_mode(fd, &cfg, turn, depth);
                if rc < 0 {
                    log::warn!(
                        "framebuffer found at rotation {found}, {found_bpp} bpp; switching to {turn:?}, {depth:?} failed: {rc}"
                    );
                    for (note, path, _) in &notes {
                        if *note {
                            let _ = std::fs::remove_file(path);
                        }
                    }
                } else {
                    rotate = turn.unwrap_or(found);
                    fb::fbink_get_state(&cfg, &mut st);
                    if depth.is_some() {
                        bpp = st.bpp;
                    }
                    log::info!("framebuffer found at rotation {found}, {found_bpp} bpp; now {rotate}, {bpp} bpp");
                }
            }

            let origin = Layout::fbink_origin(st.view_hori_origin, st.view_vert_origin, st.view_vert_offset);
            let text = |chars: &[std::ffi::c_char]| CStr::from_ptr(chars.as_ptr()).to_string_lossy().into_owned();
            let name = text(&st.device_name);
            let session = DisplaySession {
                fbink_version: CStr::from_ptr(fb::fbink_version()).to_string_lossy().into_owned(),
                device_name: name.clone(),
                codename: text(&st.device_codename),
                platform: text(&st.device_platform),
                device_id: st.device_id,
                view_width: st.view_width,
                view_height: st.view_height,
                view_hori_origin: origin.0 as u8,
                view_vert_origin: origin.1 as u8,
                screen_width: st.screen_width,
                screen_height: st.screen_height,
                stride: st.scanline_stride,
                bpp: st.bpp,
                pixel_format: pixel_format_name(st.pixel_format),
                has_color_panel: st.has_color_panel,
                has_eclipse_wfm: st.has_eclipse_wfm,
                dpi: st.screen_dpi as u32,
                is_mtk: st.is_mtk,
                inverted: st.inverted_grayscale,
            };

            // A screen Verso can't drive yet: say so on it, since the log
            // isn't where a user looks.
            let fail = |msg: String| -> Result<Self> {
                log::error!(
                    "FBInk {}: {} ({}, {}, id={:#06x}), view {}x{}+{}+{}, screen {}x{}, stride {}, {} bpp, pxfmt={}, color={}, eclipse={}, {} dpi, mtk={}, inverted={}",
                    session.fbink_version,
                    session.device_name,
                    session.codename,
                    session.platform,
                    session.device_id,
                    session.view_width,
                    session.view_height,
                    session.view_hori_origin,
                    session.view_vert_origin,
                    session.screen_width,
                    session.screen_height,
                    session.stride,
                    session.bpp,
                    session.pixel_format,
                    session.has_color_panel,
                    session.has_eclipse_wfm,
                    session.dpi,
                    session.is_mtk,
                    session.inverted,
                );
                print_refusal(fd, &msg);
                if rotate != launch_rotate || bpp != launch_bpp {
                    // Nothing else hands them back when Verso never starts.
                    wait_for_complete_logged(fd, 0, "open::fail");
                    hand_back_mode(
                        fd,
                        &cfg,
                        (rotate != launch_rotate).then_some(launch_rotate),
                        (bpp != launch_bpp).then_some(launch_bpp),
                    );
                }
                fb::fbink_close(fd);
                Err(Unsupported(msg).into())
            };
            let Some(format) = Format::from_fbink(st.bpp, &session.pixel_format) else {
                return fail(format!(
                    "only 8-bit and 32-bit screens are supported, this one is {} bpp ({})",
                    st.bpp, session.pixel_format
                ));
            };
            let (width, height) = (st.view_width, st.view_height);
            let layout = Layout {
                format,
                stride: st.scanline_stride as usize,
                origin,
                width,
                height,
                inverted: st.inverted_grayscale,
            };
            if !layout.fits_screen(st.screen_width, st.screen_height) {
                return fail(format!(
                    "the screen's viewport ({width}x{height}+{}+{}) exceeds the {}x{} panel",
                    layout.origin.0, layout.origin.1, st.screen_width, st.screen_height
                ));
            }
            let Some(needed) = layout.required_len() else {
                return fail(format!(
                    "the screen's viewport ({width}x{height}+{}+{}) doesn't fit its {}-byte rows",
                    layout.origin.0, layout.origin.1, layout.stride
                ));
            };
            let mut fb_len = 0usize;
            let ptr = fb::fbink_get_fb_pointer(fd, &mut fb_len);
            if ptr.is_null() || fb_len < needed {
                return fail(format!("framebuffer mapping is missing or too small ({fb_len} bytes)"));
            }

            let caps = PanelCaps {
                has_color_panel: st.has_color_panel,
                has_eclipse_wfm: st.has_eclipse_wfm && (!setup.eclipse_needs_32bpp || st.bpp == 32),
                is_mtk: st.is_mtk,
                column: setup.column,
            };
            let rendering = DarkRendering::for_panel(caps, st.bpp);
            let vinfo = var_info();
            let left = || -> Option<u8> { std::fs::read_to_string(grayscale_marker_path()).ok()?.trim().parse().ok() };
            let grayscale = match setup.column {
                Column::Kindle => (rendering == DarkRendering::DriverNight && vinfo.bits_per_pixel == 8).then(|| {
                    // Like the rotation: a marker left by a Verso (and launcher)
                    // that died in dark mode holds Amazon's value, while the
                    // driver may still be in our night mode.
                    let left = left();
                    if let Some(left) = left {
                        log::info!(
                            "driver night mode: fb grayscale {} found, {left} left to hand back",
                            vinfo.grayscale
                        );
                    }
                    GrayscaleFlag::at_launch(vinfo.grayscale as u8, left)
                }),
                // The switch has no getter, and Kobo's UI is handed back
                // with night mode off: start from off, whatever a Verso that
                // died dark left.
                Column::Kobo { .. } => (rendering == DarkRendering::DriverNight).then(|| {
                    if let Err(e) = hwtcon_night(false) {
                        log::warn!("driver night mode: couldn't switch it off at start: {e}");
                    }
                    if left().is_some() {
                        let _ = std::fs::remove_file(grayscale_marker_path());
                    }
                    GrayscaleFlag::new(GRAYSCALE_8BIT)
                }),
            };
            let align = (setup.column != Column::Kindle && st.is_mtk).then_some(KOBO_MTK_ALIGN);

            Ok(Self {
                fd,
                cfg,
                fb: ptr,
                fb_len,
                writer: Writer::new(layout),
                width,
                height,
                orientation: Orientation::Portrait,
                dpi: st.screen_dpi as u32,
                name,
                session,
                touch_swap_axes: st.touch_swap_axes,
                touch_mirror_x: st.touch_mirror_x,
                touch_mirror_y: st.touch_mirror_y,
                flash_fence: FlashFence::default(),
                dark_refresh: DarkRefresh::default(),
                rendering,
                grayscale,
                rotate,
                launch_rotate,
                bpp,
                launch_bpp,
                caps,
                align,
                unreliable_wait_for: setup.unreliable_wait_for,
                swipe: Swipe::default(),
                last_dark: None,
                failed_refreshes: 0,
            })
        }
    }

    pub fn set_dark_refresh(&mut self, dark: DarkRefresh) {
        if self.dark_refresh != dark {
            log::info!("dark mode refresh: {dark:?}");
            self.dark_refresh = dark;
        }
    }

    pub fn dark_refresh(&self) -> DarkRefresh {
        self.dark_refresh
    }

    pub fn rendering(&self) -> DarkRendering {
        self.rendering
    }

    /// The grayscale flag found at startup, where Verso owns it.
    pub fn grayscale_found(&self) -> Option<u8> {
        self.grayscale.map(|g| g.found())
    }

    /// The panel's capabilities as the waveform rules see them.
    pub fn caps(&self) -> PanelCaps {
        self.caps
    }

    /// The framebuffer's native rotation found at open.
    pub fn rotate_found(&self) -> u32 {
        self.launch_rotate
    }

    /// The framebuffer's bit depth found at open.
    #[cfg_attr(not(feature = "kobo"), allow(dead_code))]
    pub fn bpp_found(&self) -> u32 {
        self.launch_bpp
    }

    /// Puts back the rotation and bit depth found at open when handing the
    /// display back at exit, if Verso changed them.
    fn hand_back_mode(&mut self) {
        let rotate = (self.launch_rotate != self.rotate).then_some(self.launch_rotate);
        let bpp = (self.launch_bpp != self.bpp).then_some(self.launch_bpp);
        if rotate.is_some() || bpp.is_some() {
            self.wait_for_complete_via("hand_back_mode/pending", "hand_back_mode/tail");
        }
        // SAFETY: valid fd and config; nothing draws after this.
        unsafe { hand_back_mode(self.fd, &self.cfg, rotate, bpp) };
    }

    /// Puts back the session's upright rotation if the framebuffer was turned
    /// while Verso slept. Amazon's UI, running for its sleep screen, turned
    /// an Oasis 3 held upside down: Verso's frame showed upside down while
    /// touches still mapped the old way. The wake's full redraw follows.
    /// Under driver night mode it also notes the grayscale flag the driver
    /// has now, so the next frame sets it back if it changed while asleep.
    pub fn restore_rotation(&mut self) {
        // SAFETY: valid fd and config.
        let rc = unsafe { fb::fbink_reinit(self.fd, &self.cfg) };
        if rc < 0 {
            log::warn!("fbink_reinit after wake failed: {rc}");
            return;
        }
        let vinfo = var_info();
        // A Kobo's night mode isn't in the grayscale flag.
        if self.caps.column == Column::Kindle
            && let Some(flag) = &mut self.grayscale
            && vinfo.grayscale as u8 != flag.current()
        {
            log::info!("driver night mode: fb grayscale {} -> {} while asleep", flag.current(), vinfo.grayscale);
            flag.observed(vinfo.grayscale as u8);
        }
        let found = vinfo.rotate;
        if found != self.rotate {
            // SAFETY: valid fd and config.
            let rc = unsafe {
                fb::fbink_set_fb_info(self.fd, self.rotate, KEEP_CURRENT_BITDEPTH, KEEP_CURRENT_GRAYSCALE, &self.cfg)
            };
            if rc < 0 {
                log::warn!(
                    "framebuffer turned to rotation {found} while asleep; turning it back to {} failed: {rc}",
                    self.rotate
                );
            } else {
                log::info!("framebuffer turned to rotation {found} while asleep; turned it back to {}", self.rotate);
            }
        }
        if rc > 0 || found != self.rotate {
            self.refresh_fbink_mapping();
        }
    }

    /// Refreshes FBInk state and framebuffer mapping after `fbink_set_fb_info`
    /// (which calls `fbink_reinit`). Updates `writer` and `session.inverted`
    /// and returns whether `writer.inverted()` changed.
    fn refresh_fbink_mapping(&mut self) -> bool {
        // SAFETY: valid fd and config, zeroed C struct.
        let mut st: fb::FBInkState = unsafe { std::mem::zeroed() };
        unsafe { fb::fbink_get_state(&self.cfg, &mut st) };
        let mut fb_len = 0usize;
        // SAFETY: valid fd.
        let ptr = unsafe { fb::fbink_get_fb_pointer(self.fd, &mut fb_len) };
        if !ptr.is_null() && self.writer.required_len().is_some_and(|n| fb_len >= n) {
            self.fb = ptr;
            self.fb_len = fb_len;
        } else {
            log::warn!("driver night mode: fbink_get_fb_pointer returned ptr={ptr:?} len={fb_len}");
        }
        let changed = self.writer.inverted() != st.inverted_grayscale;
        self.writer.set_inverted(st.inverted_grayscale);
        self.session.inverted = st.inverted_grayscale;
        changed
    }

    /// Sets the driver's grayscale flag for a `dark` canvas, or back to the
    /// value found (`None`), per `GrayscaleFlag`. Returns `true` if
    /// `writer.inverted()` changed and `/dev/fb0` needs a full rewrite.
    fn sync_grayscale(&mut self, dark: Option<bool>) -> bool {
        let Some(mut flag) = self.grayscale else { return false };
        let Some(to) = flag.switch(dark) else {
            self.grayscale = Some(flag);
            return false;
        };
        self.wait_for_complete_via("sync_grayscale/pending", "sync_grayscale/tail");
        let from = flag.current();
        let marker = grayscale_marker_path();
        let result = if !flag.changed()
            && let Err(e) = std::fs::write(&marker, flag.found().to_string())
        {
            Err(format!("couldn't write {}: {e}", marker.display()))
        } else if self.caps.column == Column::Kindle {
            // SAFETY: valid fd and config.
            let rc =
                unsafe { fb::fbink_set_fb_info(self.fd, KEEP_CURRENT_ROTATE, KEEP_CURRENT_BITDEPTH, to, &self.cfg) };
            if rc < 0 { Err(format!("fbink_set_fb_info({to}) failed: {rc}")) } else { Ok(()) }
        } else {
            hwtcon_night(to == GRAYSCALE_8BIT_INVERTED).map_err(|e| format!("couldn't write {HWTCON_CMD}: {e}"))
        };
        match result {
            Ok(()) => flag.switched(to),
            Err(why) => {
                flag.refused(to);
                if to == GRAYSCALE_8BIT_INVERTED {
                    log::warn!("driver night mode didn't engage ({why}): dark mode uses light waveforms until it does");
                } else {
                    log::warn!("driver night mode: couldn't set fb grayscale {from} -> {to} ({why})");
                }
            }
        }
        if !flag.changed() {
            let _ = std::fs::remove_file(&marker);
        }
        self.grayscale = Some(flag);
        if flag.current() == from {
            return false;
        }
        let changed = if self.caps.column == Column::Kindle {
            self.refresh_fbink_mapping()
        } else {
            // FBInk doesn't know about the switch: the writer inverts to match.
            let night = flag.night();
            self.session.inverted = night;
            let changed = self.writer.inverted() != night;
            self.writer.set_inverted(night);
            changed
        };
        log::info!("driver night mode: fb grayscale {from} -> {to} (inverted={})", self.writer.inverted());
        changed
    }

    /// Puts back the grayscale flag found at startup when handing the
    /// display back at exit.
    pub fn hand_back_grayscale(&mut self) {
        self.sync_grayscale(None);
    }

    /// Tells the user on screen that Verso can't run here, and why.
    pub fn show_refusal(&self, reason: &str) {
        print_refusal(self.fd, reason);
    }

    /// Swipes the next `present`'s page turn in (`waveform::Swipe`).
    pub fn set_next_swipe(&mut self, swipe: Option<TurnDirection>) {
        self.swipe.request(swipe);
    }

    pub fn present(&mut self, canvas: &Canvas, updates: &[Update]) -> Result<()> {
        let (cw, ch) = self.orientation.screen_size(self.width, self.height);
        if (canvas.width(), canvas.height()) != (cw, ch) {
            bail!("canvas is {}x{}, expected {cw}x{ch}", canvas.width(), canvas.height());
        }
        let canvas_bounds = canvas.bounds();
        let dark = canvas.is_dark();
        if self.last_dark.is_some_and(|was| was != dark) || self.last_dark.is_none() && dark {
            if dark {
                log::info!("dark mode on ({:?} rendering)", self.rendering);
            } else {
                log::info!("dark mode off");
            }
        }
        self.last_dark = Some(dark);
        let polarity_changed = self.sync_grayscale(Some(dark));
        let rendering = self.rendering.for_frame(self.grayscale.is_some_and(|g| g.night()));
        let full_screen = [Update { rect: canvas_bounds, mode: RefreshMode::Full }];
        let updates = if polarity_changed { &full_screen[..] } else { updates };
        let mut swipe = self.swipe.plan(
            updates,
            canvas_bounds,
            dark.then_some(rendering),
            self.orientation,
            std::time::Instant::now(),
        );
        if let Some(plan) = swipe.filter(|p| p.set_first) {
            // SAFETY: plain FFI call; FBInk checks the platform.
            let rc = unsafe { fb::fbink_mtk_set_swipe_data(swipe_index(plan.dir), SWIPE_STEPS) };
            if rc < 0 {
                log::warn!("page turn animation off for this session: fbink_mtk_set_swipe_data failed: {rc}");
                self.swipe.failed();
                swipe = None;
            } else {
                // The direction is in framebuffer coordinates; whether the
                // kernel reads it that way on a Kindle whose upright rotate
                // isn't 0 is unchecked, so the first swipe says which it was.
                if self.swipe.is_unset() {
                    log::info!("page turn animation: first swipe {:?} at fb rotate {}", plan.dir, self.rotate);
                }
                self.swipe.set(plan.dir);
            }
        }
        for (i, u) in updates.iter().enumerate() {
            if u.rect.intersect(&canvas_bounds).is_none() {
                continue;
            }
            // Let any in-flight flash finish before writing new pixels over it.
            self.wait_for_pending_flash("present/pending_flash");
            // SAFETY: the mapping is valid and at least `fb_len` bytes for as long
            // as the FBInk session is open (checked in `open`), and only we use it.
            let pixels = unsafe { std::slice::from_raw_parts_mut(self.fb, self.fb_len) };
            // The refresh region is in framebuffer coordinates: FBInk's
            // refresh doesn't add the viewport origin itself.
            let copying = std::time::Instant::now();
            let Some(r) = self.writer.write(canvas, u.rect, self.orientation, pixels) else { continue };
            log::debug!("copied {}x{} ({:?}) in {:?}", r.w, r.h, self.orientation, copying.elapsed());
            let r = match self.align {
                Some(to) => align_region(r, to, self.session.screen_width, self.session.screen_height),
                None => r,
            };
            let plan = plan_refresh(u.mode, dark, self.caps(), rendering, self.dark_refresh);
            self.cfg.wfm_mode = plan.waveform.to_fbink();
            self.cfg.is_flashing = plan.is_flashing;
            // FBInk then picks the waveform and update mode itself.
            let animated = swipe.is_some_and(|s| s.update == i);
            self.cfg.is_animated = animated;
            // SAFETY: FFI call with a valid fd and config.
            let rc = match swipe.filter(|_| animated && dark) {
                Some(s) => self.send_night_swipe(r.x as u32, r.y as u32, r.w as u32, r.h as u32, s.dir),
                None => unsafe {
                    fb::fbink_refresh(self.fd, r.y as u32, r.x as u32, r.w as u32, r.h as u32, &self.cfg)
                },
            };
            self.cfg.is_animated = false;
            if animated {
                self.swipe.played(std::time::Instant::now());
            }
            if rc < 0 {
                self.failed_refreshes += 1;
                log::warn!("refresh of {r:?} ({:?}) failed: {rc}", u.mode);
            } else if plan.mark_flash_fence && !animated {
                // SAFETY: reads FBInk's marker for the refresh just sent.
                let marker = unsafe { fb::fbink_get_last_marker() };
                self.flash_fence.mark_flash(marker);
            }
        }
        Ok(())
    }

    /// Whether the framebuffer still holds `canvas`, as last presented.
    pub fn check_frame(&mut self, canvas: &Canvas) -> FrameCheck {
        // SAFETY: as in `present`. Others can write the memory meanwhile, which
        // is what this looks for; a torn read only changes the answer.
        let pixels = unsafe { std::slice::from_raw_parts(self.fb, self.fb_len) };
        self.writer.check(canvas, self.orientation, pixels)
    }

    fn wait_for_marker(&self, marker: u32, path: &str) {
        if self.unreliable_wait_for {
            std::thread::sleep(UNRELIABLE_WAIT);
            return;
        }
        // SAFETY: FFI call with a valid fd; marker 0 means "the last refresh we sent".
        let rc = unsafe { wait_for_complete_logged(self.fd, marker, path) };
        if rc < 0 {
            log::warn!("waiting for refresh {marker} ({path}) to complete failed: {rc}");
        }
    }

    /// A swipe under driver night mode, as KOReader sends it: GLKW16, full,
    /// with the swipe flag. FBInk would force AUTO + partial, which the PW6
    /// driver doesn't animate in night mode.
    fn send_night_swipe(&self, x: u32, y: u32, w: u32, h: u32, dir: SwipeDir) -> i32 {
        static MARKER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x5000_0000);
        let update = MtkUpdate {
            region: [y, x, w, h],
            waveform_mode: MTK_WAVEFORM_MODE_GLKW16,
            update_mode: UPDATE_MODE_FULL,
            update_marker: MARKER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            temp: TEMP_USE_AMBIENT,
            flags: MTK_EPDC_FLAG_ENABLE_SWIPE,
            swipe_data: [u32::from(swipe_index(dir)), u32::from(SWIPE_STEPS)],
            hist_bw_waveform_mode: 1,
            hist_gray_waveform_mode: 2,
            ..Default::default()
        };
        // SAFETY: a valid fb fd and a struct with the driver's layout (size asserted).
        unsafe { libc::ioctl(self.fd, MXCFB_SEND_UPDATE_MTK as _, &update as *const MtkUpdate) }
    }

    fn wait_for_pending_flash(&mut self, path: &str) {
        if let Some(marker) = self.flash_fence.take_before_write() {
            self.wait_for_marker(marker, path);
        }
    }

    fn wait_for_complete_via(&mut self, pending_path: &str, tail_path: &str) {
        // SAFETY: reads FBInk's last sent refresh marker.
        let last = unsafe { fb::fbink_get_last_marker() };
        let (pending, tail) = self.flash_fence.take_for_barrier(last);
        if let Some(marker) = pending {
            self.wait_for_marker(marker, pending_path);
        }
        if let Some(marker) = tail {
            self.wait_for_marker(marker, tail_path);
        }
    }

    pub fn wait_for_complete(&mut self) {
        self.wait_for_complete_via("wait_for_complete/pending", "wait_for_complete/tail");
    }
}

/// Clears the screen and prints, centred, that Verso can't run on this
/// device and why. The launcher saves a problem report and keeps the message
/// up for a few seconds before the device's home screen comes back.
pub fn print_refusal(fd: i32, reason: &str) {
    let device = crate::platform::device_name();
    let reports = if cfg!(feature = "kobo") { ".adds/verso/reports" } else { "verso/reports" };
    let lines = [
        format!("Verso can't run on this {device} yet:"),
        reason.to_owned(),
        format!("A problem report is saved in {reports}."),
        format!("The {device}'s home screen comes back in a moment."),
    ];
    // SAFETY: FFI calls with an open FBInk fd and a valid, zero-initialised
    // config; the strings outlive the calls.
    unsafe {
        let mut cfg: fb::FBInkConfig = std::mem::zeroed();
        cfg.is_quiet = true;
        cfg.is_flashing = true;
        let rc = fb::fbink_cls(fd, &cfg, std::ptr::null(), false);
        if rc < 0 {
            log::warn!("refusal screen fbink_cls failed: {rc}");
        }
        cfg.is_flashing = false;
        cfg.is_centered = true;
        cfg.is_halfway = true;
        let mut row: i16 = -4;
        for line in lines {
            let text = CString::new(line.replace('\0', " ")).unwrap_or_default();
            cfg.row = row;
            let rows = fb::fbink_print(fd, text.as_ptr(), &cfg);
            if rows < 0 {
                log::warn!("refusal screen fbink_print failed: {rows}");
            }
            row = row.saturating_add(rows.clamp(1, 8) as i16 + 1);
        }
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // Don't hand the display back to the launcher mid-flash on an error exit.
        self.wait_for_pending_flash("drop/pending_flash");
        self.hand_back_grayscale();
        self.hand_back_mode();
        // SAFETY: closes the session opened in `open`; the mapping isn't used after this.
        unsafe { fb::fbink_close(self.fd) };
    }
}

/// FBInk's copy of the framebuffer's variable info, as of its last
/// `fbink_init` or `fbink_reinit`.
fn var_info() -> fb::fb_var_screeninfo {
    // SAFETY: zeroed C structs FBInk fills in.
    unsafe {
        let mut vinfo: fb::fb_var_screeninfo = std::mem::zeroed();
        let mut finfo: fb::fb_fix_screeninfo = std::mem::zeroed();
        fb::fbink_get_fb_info(&mut vinfo, &mut finfo);
        vinfo
    }
}

/// Restores the framebuffer's 8-bit grayscale flag outside a live `Display`
/// session (called by the launcher after a crash).
pub fn restore_fb_grayscale(orig: u8) {
    set_fb_info_outside_session("restore-fb-grayscale", KEEP_CURRENT_ROTATE, KEEP_CURRENT_BITDEPTH, orig);
}

/// Restores the framebuffer's native rotation outside a live `Display`
/// session (called by the launcher after a crash).
pub fn restore_fb_rotate(orig: u32) {
    set_fb_info_outside_session("restore-fb-rotate", orig, KEEP_CURRENT_BITDEPTH, KEEP_CURRENT_GRAYSCALE);
}

/// Restores the framebuffer's bit depth outside a live `Display` session
/// (called by the launcher after a crash).
#[cfg_attr(not(feature = "kobo"), allow(dead_code))]
pub fn restore_fb_bpp(orig: u32) {
    let Ok(bpp) = u8::try_from(orig) else {
        eprintln!("restore-fb-bpp: no such depth: {orig}");
        return;
    };
    set_fb_info_outside_session("restore-fb-bpp", KEEP_CURRENT_ROTATE, bpp, KEEP_CURRENT_GRAYSCALE);
}

fn set_fb_info_outside_session(what: &str, rotate: u32, bpp: u8, grayscale: u8) {
    // SAFETY: plain FFI calls; FBInkConfig is valid when zeroed.
    unsafe {
        let fd = fb::fbink_open();
        if fd < 0 {
            eprintln!("{what}: fbink_open failed: {fd}");
            return;
        }
        let mut cfg: fb::FBInkConfig = std::mem::zeroed();
        cfg.is_quiet = true;
        cfg.no_viewport = true;
        if fb::fbink_init(fd, &cfg) < 0 {
            eprintln!("{what}: fbink_init failed");
            fb::fbink_close(fd);
            return;
        }
        let rc = fb::fbink_set_fb_info(fd, rotate, bpp, grayscale, &cfg);
        if rc < 0 {
            eprintln!("{what}: fbink_set_fb_info(rotate {rotate}, bpp {bpp}, grayscale {grayscale}) failed: {rc}");
        }
        fb::fbink_close(fd);
    }
}
