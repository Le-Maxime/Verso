//! Kobo backend, not written yet (the kobo-support plan, Phase 3 on).
//! `open` identifies the device through FBInk, names it and refuses to run,
//! so `cargo kobo-build` links the whole app. It draws nothing: Nickel still
//! owns the screen until the Kobo launcher exists.

use std::ffi::CStr;

use anyhow::{Result, bail};
use fbink_sys as fb;

use super::{Platform, Unsupported, kobo_profiles};

pub fn open() -> Result<Box<dyn Platform>> {
    // SAFETY: plain FFI calls. FBInkConfig and FBInkState are C structs for
    // which all-zero is a valid (default) value, as FBInk documents.
    let st = unsafe {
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
        fb::fbink_close(fd);
        st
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
    Err(Unsupported("Verso for Kobo is still being written".into()).into())
}
