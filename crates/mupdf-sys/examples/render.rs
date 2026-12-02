//! Renders pages of a PDF or comic (CBZ, CBT) to PNG with MuPDF and prints how long each took, to
//! measure the engine without the app, on the desktop or the Kindle.
//!
//!   cargo run --release -p mupdf-sys --example render -- FILE OUT_DIR [FIRST [LAST]] [--width PX] [--rgb]
//!
//! Pages are 0-based and drawn --width pixels across (default 1236, a
//! Paperwhite 6 in portrait), in gray unless --rgb. "first" includes loading
//! and interpreting the page; "again" redraws it from the kept display list,
//! as the next part of the same page would be. OUT_DIR "-" writes no images.

use std::ffi::{CStr, CString};
use std::time::Instant;

use mupdf_sys::*;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut width = 1236;
    let mut n = 1;
    if let Some(i) = args.iter().position(|a| a == "--width") {
        width = args[i + 1].parse().expect("--width PX");
        args.drain(i..i + 2);
    }
    if let Some(i) = args.iter().position(|a| a == "--rgb") {
        n = 3;
        args.remove(i);
    }
    let (path, out) = (&args[0], &args[1]);
    unsafe {
        let ctx = vm_ctx_new(32 << 20);
        assert!(!ctx.is_null());
        let err = || CStr::from_ptr(vm_error(ctx)).to_string_lossy().into_owned();
        let mut doc = std::ptr::null_mut();
        let t = Instant::now();
        let code = vm_open(ctx, CString::new(path.as_str()).unwrap().as_ptr(), &mut doc);
        assert_eq!(code, VM_OK, "open: {}", err());
        let mut count = 0;
        vm_page_count(ctx, doc, &mut count);
        println!("open {:?}, {count} pages", t.elapsed());
        let first: i32 = args.get(2).map_or(0, |p| p.parse().unwrap());
        let last: i32 = args.get(3).map_or(first.max(count.min(5) - 1), |p| p.parse().unwrap()).min(count - 1);
        for page in first..=last {
            let (mut pw, mut ph) = (0.0, 0.0);
            assert_eq!(vm_page_size(ctx, doc, page, &mut pw, &mut ph), VM_OK, "size: {}", err());
            let scale = width as f32 / pw;
            let height = (ph * scale).round() as i32;
            let stride = width * n;
            let mut buf = vec![0u8; (stride * height) as usize];
            let mut images = 0;
            let mut draw = || {
                let t = Instant::now();
                let code =
                    vm_render(ctx, doc, page, scale, 0, 0, width, height, n, buf.as_mut_ptr(), stride, &mut images);
                assert_eq!(code, VM_OK, "render page {page}: {}", err());
                t.elapsed()
            };
            let (first, again) = (draw(), draw());
            println!(
                "page {page}: {pw}x{ph} pt -> {width}x{height}, first {first:?}, again {again:?}, images {}",
                images != 0
            );
            if out != "-" {
                let file = std::fs::File::create(format!("{out}/page-{page:03}.png")).unwrap();
                let mut png = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
                png.set_color(if n == 1 { png::ColorType::Grayscale } else { png::ColorType::Rgb });
                png.write_header().unwrap().write_image_data(&buf).unwrap();
            }
        }
        vm_doc_drop(ctx, doc);
        vm_ctx_drop(ctx);
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for l in status.lines().filter(|l| l.starts_with("VmHWM") || l.starts_with("VmRSS")) {
            println!("{l}");
        }
    }
}
