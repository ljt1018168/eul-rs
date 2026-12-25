//! Menu-bar status text rendered via CoreText into a template image.
//!
//! Why not NSStatusItem title: the system font is proportional, so even with
//! a fixed character count the pixel width jitters as digits change (1 vs 3,
//! spaces). Rendering with the monospace Menlo font at exact 2x retina scale
//! gives pixel-stable width (fixed char count + monospace) and full control.
//! The image is drawn as a macOS "template" image: alpha-only, auto-tinted to
//! match light/dark menu bar.

use serde_json::Value;
use std::ffi::{c_char, c_void, CString};
use std::ptr::{null, null_mut};
use std::time::Duration;
use tauri::AppHandle;

// Canvas: 22pt menu-bar height at 2x = 44px; font 13pt at 2x = 26px.
const CANVAS_H: usize = 44;
const FONT_PX: f64 = 26.0;
// kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast
const BITMAP_INFO: u32 = (4 << 12) | 1;
const KCF_STRING_ENCODING_UTF8: u32 = 0x08000100;

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    fn CTFontCreateWithName(
        name: *const c_void,
        size: f64,
        matrix: *const f64,
    ) -> *const c_void;
    fn CTLineCreateWithAttributedString(astr: *const c_void) -> *const c_void;
    fn CTLineGetTypographicBounds(
        line: *const c_void,
        width: *mut f64,
        ascent: *mut f64,
        descent: *mut f64,
        leading: *mut f64,
    ) -> f64;
    fn CTLineDraw(line: *const c_void, ctx: *mut c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    fn CGContextSetRGBFillColor(ctx: *mut c_void, r: f64, g: f64, b: f64, a: f64);
    fn CGContextSetTextPosition(ctx: *mut c_void, x: f64, y: f64);
    static kCGColorSpaceSRGB: *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(
        alloc: *const c_void,
        c_str: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFAttributedStringCreate(
        alloc: *const c_void,
        str: *const c_void,
        attributes: *const c_void,
    ) -> *const c_void;
    fn CFDictionaryCreateMutable(
        alloc: *const c_void,
        capacity: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *mut c_void;
    fn CFDictionaryAddValue(dict: *mut c_void, key: *const c_void, value: *const c_void);
    fn CFRelease(cf: *const c_void);
    static kCFBooleanTrue: *const c_void;
}

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    static kCTFontAttributeName: *const c_void;
    static kCTForegroundColorFromContextAttributeName: *const c_void;
}

/// Render `text` into an RGBA buffer (white glyphs, alpha coverage).
/// Returns (width, height, rgba).
pub fn render_text_rgba(text: &str) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let c_font = CString::new("Menlo-Regular").ok()?;
        let font_name =
            CFStringCreateWithCString(null(), c_font.as_ptr(), KCF_STRING_ENCODING_UTF8);
        if font_name.is_null() {
            return None;
        }
        let font = CTFontCreateWithName(font_name, FONT_PX, null());
        if font.is_null() {
            CFRelease(font_name);
            return None;
        }

        let c_text = CString::new(text).ok()?;
        let cf_text = CFStringCreateWithCString(null(), c_text.as_ptr(), KCF_STRING_ENCODING_UTF8);
        if cf_text.is_null() {
            CFRelease(font);
            CFRelease(font_name);
            return None;
        }

        let attrs = CFDictionaryCreateMutable(null(), 2, null(), null());
        CFDictionaryAddValue(attrs, kCTFontAttributeName, font);
        CFDictionaryAddValue(
            attrs,
            kCTForegroundColorFromContextAttributeName,
            kCFBooleanTrue,
        );
        let astr = CFAttributedStringCreate(null(), cf_text, attrs);
        let line = if astr.is_null() {
            null()
        } else {
            CTLineCreateWithAttributedString(astr)
        };
        if line.is_null() {
            if !astr.is_null() {
                CFRelease(astr);
            }
            CFRelease(attrs);
            CFRelease(cf_text);
            CFRelease(font);
            CFRelease(font_name);
            return None;
        }

        let mut ascent = 0f64;
        let mut descent = 0f64;
        let width = CTLineGetTypographicBounds(line, null_mut(), &mut ascent, &mut descent, null_mut());
        let canvas_w = (width.ceil() as usize).max(1) + 2;
        let mut buf = vec![0u8; canvas_w * CANVAS_H * 4];

        let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        let ctx = CGBitmapContextCreate(
            buf.as_mut_ptr() as *mut c_void,
            canvas_w,
            CANVAS_H,
            8,
            canvas_w * 4,
            space,
            BITMAP_INFO,
        );
        if ctx.is_null() {
            CFRelease(line);
            CFRelease(astr);
            CFRelease(attrs);
            CFRelease(cf_text);
            CFRelease(font);
            CFRelease(font_name);
            return None;
        }
        // White fill (template image: only the alpha channel matters).
        CGContextSetRGBFillColor(ctx, 1.0, 1.0, 1.0, 1.0);
        // Vertically center the (ascent+descent) glyph box:
        // box bottom = baseline - descent -> baseline = center + descent.
        let baseline = ((CANVAS_H as f64 - (ascent + descent)) / 2.0).max(0.0) + descent;
        CGContextSetTextPosition(ctx, 1.0, baseline);
        CTLineDraw(line, ctx);

        CFRelease(ctx);
        CFRelease(line);
        CFRelease(astr);
        CFRelease(attrs);
        CFRelease(cf_text);
        CFRelease(font);
        CFRelease(font_name);
        if !space.is_null() {
            CFRelease(space);
        }
        Some((canvas_w as u32, CANVAS_H as u32, buf))
    }
}

fn bar_text(cpu: f64, mem: f64, rx: Option<u64>, tx: Option<u64>) -> String {
    // Fixed char count + monospace font = pixel-stable width.
    // One space after each arrow; rates left-aligned in a fixed 6-char cell
    // (max realistic width "999.9K"), so arrows hug their numbers.
    let rate = |v: Option<u64>| -> String {
        let v = v.unwrap_or(0);
        let s = if v < 1024 {
            format!("{}B", v)
        } else if v < 1024 * 1024 {
            format!("{:.1}K", v as f64 / 1024.0)
        } else if v < 1024 * 1024 * 1024 {
            format!("{:.1}M", v as f64 / 1024.0 / 1024.0)
        } else {
            format!("{:.1}G", v as f64 / 1024.0 / 1024.0 / 1024.0)
        };
        format!("{:<6}", s)
    };
    format!(
        "C {:>3.0}% M {:>3.0}% ↓ {}↑ {}",
        cpu,
        mem,
        rate(rx),
        rate(tx)
    )
}

fn primary_rates(v: &Value) -> (Option<u64>, Option<u64>) {
    v.pointer("/network/interfaces")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .find(|i| i.get("primary").and_then(Value::as_bool).unwrap_or(false))
                .or_else(|| list.first())
        })
        .map(|i| {
            (
                i.get("rxRate").and_then(Value::as_u64),
                i.get("txRate").and_then(Value::as_u64),
            )
        })
        .unwrap_or((None, None))
}

/// Background thread: render the status text and update the tray icon.
pub fn spawn_title_updater(app: AppHandle, shared: super::Shared) {
    std::thread::spawn(move || {
        let mut last_text = String::new();
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            let v = shared.lock().unwrap().clone();
            let cpu = v.pointer("/cpu/usage").and_then(Value::as_f64);
            let mem = v.pointer("/memory/percent").and_then(Value::as_f64);
            if let (Some(cpu), Some(mem)) = (cpu, mem) {
                let (rx, tx) = primary_rates(&v);
                let text = bar_text(cpu, mem, rx, tx);
                if text == last_text {
                    continue;
                }
                last_text = text.clone();
                if let Some((w, h, rgba)) = render_text_rgba(&text) {
                    if let Some(tray) = app.tray_by_id("main") {
                        let img = tauri::image::Image::new_owned(rgba, w, h);
                        let _ = tray.set_icon_templated(Some(img));
                    }
                }
            }
        }
    });
}

/// CLI diagnostics for `--tray-test`: render sample texts, write PNGs, verify
/// width stability and glyph orientation (upright vs upside-down).
pub fn tray_test() {
    let samples = [
        "g".to_string(), // orientation probe: bowl above baseline, descender below
        "↓".to_string(), // arrow glyph presence probe
        "x".to_string(), // width reference for the arrow probe
        bar_text(12.0, 66.0, Some(12564), Some(3210)),
        bar_text(3.0, 66.0, Some(1048576), Some(94100)),
        bar_text(100.0, 100.0, Some(0), Some(0)),
    ];
    for (i, text) in samples.iter().enumerate() {
        match render_text_rgba(text) {
            Some((w, h, rgba)) => {
                // Alpha stats: total coverage and top/bottom half split.
                let mut top = 0usize;
                let mut bottom = 0usize;
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let a = rgba[(y * w as usize + x) * 4 + 3];
                        if a > 0 {
                            if y < h as usize / 2 {
                                top += 1;
                            } else {
                                bottom += 1;
                            }
                        }
                    }
                }
                let path = format!("/tmp/eul-tray-test-{}.png", i);
                write_png(path, w, h, &rgba);
                println!(
                    "sample {:?} -> {}x{} top={} bottom={} ({})",
                    text,
                    w,
                    h,
                    top,
                    bottom,
                    if top > bottom { "upright?" } else { "flipped?" }
                );
            }
            None => println!("sample {:?} -> RENDER FAILED", text),
        }
    }
}

fn write_png(path: String, w: u32, h: u32, rgba: &[u8]) {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(rgba);
        }
    }
    let _ = std::fs::write(path, png);
}
