//! Makes pictures out of files from the internet. This takes a moment and never happens in the thread of the window.
//! How large a picture is stands at the beginning of its file and is looked at first, so that a small file cannot fill the
//! memory.

use std::io::Cursor;

use anyhow::{Context, Result, ensure};
use gtk::{
    gdk,
    gdk_pixbuf::{Pixbuf, PixbufLoader},
    glib,
    prelude::*,
};
use image_webp::WebPDecoder;

use crate::engine::pictures::Kind;

/// How large an icon is made that has no size of its own. The largest one on the page needs this much on a monitor with
/// two pixels for each.
const SIDE: i32 = 96;
/// Pixels on one side. Nobody makes a larger icon, or a larger screenshot.
const LARGEST: (u32, u32) = (1024, 4096);

pub fn texture(kind: Kind, bytes: &[u8]) -> Result<gdk::Texture> {
    match kind {
        Kind::Svg => icon("svg", bytes),
        Kind::Png => {
            // The first part of the file, which is always this one.
            let number = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
            let size = number(16).zip(number(20)).context("The icon ends at once")?;
            ensure!(is_fitting(size, LARGEST.0), "The icon is too large");
            icon("png", bytes)
        }
        Kind::Webp => screenshot(bytes),
    }
}

fn is_fitting((width, height): (u32, u32), most: u32) -> bool {
    (1..=most).contains(&width) && (1..=most).contains(&height)
}

fn icon(kind: &str, bytes: &[u8]) -> Result<gdk::Texture> {
    let loader = PixbufLoader::with_type(kind)?;
    loader.connect_size_prepared(|loader, width, height| {
        let scale = f64::from(SIDE) / f64::from(width.max(height).max(1));
        let side = |length: i32| (f64::from(length) * scale).round().max(1.0) as i32;
        loader.set_size(side(width), side(height));
    });
    let written = loader.write(bytes);
    // GTK complains about one that is given up without this.
    let closed = loader.close();
    written.and(closed)?;
    let icon: Pixbuf = loader.pixbuf().context("There is nothing in the icon")?;
    let (width, height) = (icon.width(), icon.height());
    Ok(memory(width, height, icon.has_alpha(), &icon.read_pixel_bytes(), icon.rowstride() as usize))
}

fn screenshot(bytes: &[u8]) -> Result<gdk::Texture> {
    let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
    let (width, height) = decoder.dimensions();
    ensure!(is_fitting((width, height), LARGEST.1), "The screenshot is too large");
    let has_alpha = decoder.has_alpha();
    let mut pixels = vec![0; decoder.output_buffer_size().context("The screenshot is too large")?];
    decoder.set_memory_limit(pixels.len());
    decoder.read_image(&mut pixels)?;
    let stride = width as usize * if has_alpha { 4 } else { 3 };
    Ok(memory(width as i32, height as i32, has_alpha, &glib::Bytes::from_owned(pixels), stride))
}

fn memory(width: i32, height: i32, has_alpha: bool, pixels: &glib::Bytes, stride: usize) -> gdk::Texture {
    let format = if has_alpha { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    gdk::MemoryTexture::new(width, height, format, pixels, stride).upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A red picture with two by one pixels.
    const WEBP: [u8; 36] =
        *b"RIFF\x1c\0\0\0WEBPVP8L\x0f\0\0\0\x2f\x01\0\0\0\x07\x10\xfd\x8f\xfe\x07\x22\xa2\xff\x01\0";

    fn png(width: u32, height: u32) -> Vec<u8> {
        let pixels = glib::Bytes::from_owned(vec![200_u8; 4 * 4 * 4]);
        let small = memory(4, 4, true, &pixels, 16).save_to_png_bytes().to_vec();
        let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
        [&small[..16], &size, &small[24..]].concat()
    }

    #[test]
    fn icons() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><path d="M0 0h20v10h-20z"/></svg>"#;
        let drawn = texture(Kind::Svg, svg).unwrap();
        assert_eq!((drawn.width(), drawn.height()), (SIDE, SIDE / 2));
        let drawn = texture(Kind::Png, &png(4, 4)).unwrap();
        assert_eq!((drawn.width(), drawn.height()), (SIDE, SIDE));
    }

    #[test]
    fn screenshots() {
        let drawn = texture(Kind::Webp, &WEBP).unwrap();
        assert_eq!((drawn.width(), drawn.height()), (2, 1));
    }

    #[test]
    fn nothing_that_is_broken_or_too_large_becomes_one() {
        for (kind, bytes) in [
            (Kind::Svg, b"<svg".to_vec()),
            (Kind::Svg, b"<html></html>".to_vec()),
            (Kind::Png, Vec::new()),
            (Kind::Png, b"no picture, but long enough to have a size".to_vec()),
            (Kind::Png, png(4, 4)[..60].to_vec()),
            (Kind::Png, png(100_000, 100_000)),
            (Kind::Webp, Vec::new()),
            (Kind::Webp, WEBP[..30].to_vec()),
        ] {
            assert!(texture(kind, &bytes).is_err(), "{kind:?} {bytes:?}");
        }
    }
}
