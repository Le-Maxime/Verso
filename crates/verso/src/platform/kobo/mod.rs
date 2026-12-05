//! Kobo backend, not written yet past the model check (the kobo-support
//! plan, Phase 3 on). `open` identifies the device through FBInk and names
//! it. A model Verso refuses (sunxi, or older than 2018) gets the Unsupported
//! screen; any other still refuses to run without drawing, so
//! `cargo kobo-build` links the whole app while Nickel owns the screen.

use std::ffi::CStr;

use anyhow::{Result, bail};
use fbink_sys as fb;

use super::eink::display::print_refusal;
use super::{Platform, Unsupported, kobo_profiles};

pub fn open() -> Result<Box<dyn Platform>> {
    // SAFETY: plain FFI calls. FBInkConfig and FBInkState are C structs for
    // which all-zero is a valid (default) value, as FBInk documents.
    let (fd, st) = unsafe {
        let fd = fb::fbink_open();
        if fd < 0 {
            bail!("can't open the framebuffer");
        }
        let mut cfg: fb::FBInkConfig = std::mem::zeroed();
        cfg.is_quiet = true;
        if fb::fbink_init(fd, &cfg) < 0 {
            fb::fbink_close(fd);
            bail!("FBInk failed to initialise");
        }
        let mut st: fb::FBInkState = std::mem::zeroed();
        fb::fbink_get_state(&cfg, &mut st);
        (fd, st)
    };
    super::set_device_name(kobo_profiles::device_name(st.device_id));
    // SAFETY: FBInk fills these as NUL-terminated strings.
    let text = |chars: &[std::ffi::c_char]| unsafe { CStr::from_ptr(chars.as_ptr()) }.to_string_lossy().into_owned();
    log::info!(
        "device: {} ({}, {}, id={}), {}x{}, {} bpp, mtk={}, sunxi={}, tolino={}",
        text(&st.device_name),
        text(&st.device_codename),
        text(&st.device_platform),
        st.device_id,
        st.screen_width,
        st.screen_height,
        st.bpp,
        st.is_mtk,
        st.is_sunxi,
        st.is_tolino,
    );
    let refusal = kobo_profiles::refusal(st.device_id, st.is_sunxi);
    if let Some(reason) = &refusal {
        print_refusal(fd, reason);
    }
    // SAFETY: closes the session opened above; nothing uses it after this.
    unsafe { fb::fbink_close(fd) };
    Err(Unsupported(refusal.unwrap_or_else(|| "Verso for Kobo is still being written".into())).into())
}
