//! Image decoding with Pillow's conversions, and the `.r565`, `.nbg` and `.nspr` writers'
//! pixel work, as `build_assets.py` does it.

use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageBuffer, ImageReader};
use pagerctl::Color;
use pagerctl::formats::{self, Plane};

use crate::Error;
use crate::resample::{resize, resize_rgba};

/// A decoded image, and the transparent colour Pillow keeps aside for a 16-bit PNG.
pub struct Source {
    img: DynamicImage,
    /// A 16-bit grey or RGB PNG's `tRNS` colour, as written (grey repeated three times).
    trns16: Option<[u16; 3]>,
}

/// Opens an image by its contents, as `Image.open` does.
pub fn open(path: &Path) -> Result<Source, Error> {
    let err = |e: &dyn std::fmt::Display| Error(format!("{}: {e}", path.display()));
    let bytes = std::fs::read(path).map_err(|e| err(&e))?;
    if let Some(src) = png16_with_trns(&bytes).map_err(|e| err(&e))? {
        return Ok(src);
    }
    let img = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| err(&e))?
        .decode()
        .map_err(|e| err(&e))?;
    Ok(Source { img, trns16: None })
}

/// A 16-bit grey or RGB PNG with a `tRNS` colour, decoded without expanding it to alpha, or
/// `None` for any other file.
///
/// The image crate turns the colour into an alpha channel, comparing all 16 bits. Pillow reads
/// the samples as for any 16-bit PNG and keeps the colour aside, then compares it with the
/// samples only when converting to RGBA, after they are cut to 8 bits (see [`to_rgba`]).
fn png16_with_trns(bytes: &[u8]) -> Result<Option<Source>, png::DecodingError> {
    use png::{BitDepth, ColorType};
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(None);
    }
    // Leave a malformed file to the image crate, for its error.
    let Ok(mut reader) = png::Decoder::new(Cursor::new(bytes)).read_info() else {
        return Ok(None);
    };
    let info = reader.info();
    let (w, h, colour) = (info.width, info.height, info.color_type);
    let trns = match (&info.trns, info.bit_depth, colour) {
        (Some(t), BitDepth::Sixteen, ColorType::Grayscale | ColorType::Rgb) => t.to_vec(),
        _ => return Ok(None),
    };
    let be = |b: &[u8]| -> Vec<u16> {
        b.as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect()
    };
    let t = be(&trns);
    let trns16 = match (colour, t.as_slice()) {
        (ColorType::Grayscale, &[g, ..]) => [g; 3],
        (ColorType::Rgb, &[r, g, b, ..]) => [r, g, b],
        _ => return Ok(None), // a short tRNS: Pillow refuses it, as the image crate will
    };
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let frame = reader.next_frame(&mut buf)?;
    let samples = be(&buf[..frame.buffer_size()]);
    let img = match colour {
        ColorType::Grayscale => ImageBuffer::from_raw(w, h, samples).map(DynamicImage::ImageLuma16),
        _ => ImageBuffer::from_raw(w, h, samples).map(DynamicImage::ImageRgb16),
    };
    Ok(img.map(|img| Source {
        img,
        trns16: Some(trns16),
    }))
}

/// A 16-bit colour or alpha sample to 8 bits, as Pillow reads 16-bit PNGs: the high byte.
fn high(v: u16) -> u8 {
    (v >> 8) as u8
}

/// A 16-bit grey sample to 8 bits. Pillow keeps 16-bit grey whole (mode `I;16`) and its
/// conversion to RGB clips it, rather than taking the high byte as for colour.
fn clip(v: u16) -> u8 {
    v.min(255) as u8
}

/// `Image.convert("RGBA")`: grey is replicated, and a missing alpha is opaque. Palettes and
/// 8-bit `tRNS` transparency are already expanded by the decoder.
///
/// A 16-bit PNG's `tRNS` colour is applied as Pillow's `rgbT2a` does: a pixel whose 8-bit
/// colour equals the low byte of each of the colour's samples turns transparent.
pub fn to_rgba(src: &Source) -> Plane<[u8; 4]> {
    let rgba = convert_rgba(&src.img);
    match src.trns16 {
        None => rgba,
        Some(t) => {
            let key = t.map(|v| (v & 0xff) as u8);
            rgba.map(|[r, g, b, a]| {
                if [r, g, b] == key {
                    [r, g, b, 0]
                } else {
                    [r, g, b, a]
                }
            })
        }
    }
}

fn convert_rgba(img: &DynamicImage) -> Plane<[u8; 4]> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let data = match img {
        DynamicImage::ImageLuma8(b) => b.pixels().map(|p| [p[0], p[0], p[0], 255]).collect(),
        DynamicImage::ImageLumaA8(b) => b.pixels().map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        DynamicImage::ImageRgb8(b) => b.pixels().map(|p| [p[0], p[1], p[2], 255]).collect(),
        DynamicImage::ImageRgba8(b) => b.pixels().map(|p| p.0).collect(),
        DynamicImage::ImageLuma16(b) => b
            .pixels()
            .map(|p| {
                let v = clip(p[0]);
                [v, v, v, 255]
            })
            .collect(),
        DynamicImage::ImageLumaA16(b) => b
            .pixels()
            .map(|p| {
                let v = high(p[0]);
                [v, v, v, high(p[1])]
            })
            .collect(),
        DynamicImage::ImageRgb16(b) => b
            .pixels()
            .map(|p| [high(p[0]), high(p[1]), high(p[2]), 255])
            .collect(),
        DynamicImage::ImageRgba16(b) => b.pixels().map(|p| p.0.map(high)).collect(),
        other => other.to_rgba8().pixels().map(|p| p.0).collect(),
    };
    Plane::new(w, h, data)
}

/// `Image.convert("RGB")`: as [`to_rgba`], with the alpha dropped (not composited) and the
/// `tRNS` colour ignored.
pub fn to_rgb(src: &Source) -> Plane<[u8; 3]> {
    convert_rgba(&src.img).map(|[r, g, b, _]| [r, g, b])
}

fn rgb565(rgb: &Plane<[u8; 3]>) -> Plane<u16> {
    rgb.map(|[r, g, b]| Color::rgb(r, g, b).0)
}

fn encoded(r: Result<Vec<u8>, formats::EncodeError>) -> Result<Vec<u8>, Error> {
    r.map_err(|e| Error(e.to_string()))
}

/// An `.r565`: the image at full size, RGB565, as drawn.
pub fn r565(img: &Source) -> Result<Vec<u8>, Error> {
    encoded(formats::encode_r565(&rgb565(&to_rgb(img))))
}

/// An `.nbg`: the image scaled to `w` × `h` and turned native for `rot`.
pub fn nbg(img: &Source, w: usize, h: usize, rot: u16) -> Result<Vec<u8>, Error> {
    let scaled = resize(&to_rgb(img), w, h);
    encoded(formats::encode_nbg(rot, &rgb565(&scaled).to_native(rot)))
}

/// An `.nspr`: as [`nbg`], keeping the pixels whose scaled alpha is above 127.
pub fn nspr(img: &Source, w: usize, h: usize, rot: u16) -> Result<Vec<u8>, Error> {
    let scaled = resize_rgba(&to_rgba(img), w, h);
    let px = rgb565(&scaled.map(|[r, g, b, _]| [r, g, b])).to_native(rot);
    let alpha = scaled.map(|p| p[3]).to_native(rot);
    encoded(formats::encode_nspr(rot, &px, &alpha))
}
