//! Image bytes in and JPEG data URLs out: the codecs a resume upload needs
//! and the `imageBlobToJpegPages` of the Electron app's
//! `src/lib/resume/extract.ts`. No crate is available offline, so each
//! format is read by hand.

pub(crate) mod ccitt;
pub(crate) mod jpeg;
pub(crate) mod png;
pub(crate) mod webp;

use super::text;
use super::{
    ErrorCode, ResumeError, BAD_IMAGE, IMAGE_JPEG_QUALITY, IMAGE_LONG_SIDE, MAX_IMAGE_PAGES,
};

/// Decoded pixels, 8 bits per channel, row-major, top row first.
#[derive(Clone)]
pub(crate) struct Rgb {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Rgb {
    pub(crate) fn new(width: u32, height: u32) -> Rgb {
        Rgb {
            width,
            height,
            rgb: vec![0; width as usize * height as usize * 3],
        }
    }

    /// A canvas of nothing but white, as every JPEG page starts.
    pub(crate) fn white(width: u32, height: u32) -> Rgb {
        Rgb {
            width,
            height,
            rgb: vec![255; width as usize * height as usize * 3],
        }
    }

    pub(crate) fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let at = ((y as usize * self.width as usize) + x as usize) * 3;
        [self.rgb[at], self.rgb[at + 1], self.rgb[at + 2]]
    }

    pub(crate) fn set_pixel(&mut self, x: u32, y: u32, rgb: [u8; 3]) {
        let at = ((y as usize * self.width as usize) + x as usize) * 3;
        self.rgb[at] = rgb[0];
        self.rgb[at + 1] = rgb[1];
        self.rgb[at + 2] = rgb[2];
    }
}

/// JavaScript's `btoa` over bytes: the base64 of a data URL.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(triple >> 18) as usize & 63] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(triple >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[triple as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// The inverse of [`base64`]: bytes out of a data URL's payload.
#[cfg(test)]
pub(crate) fn base64_decode(text: &str) -> Vec<u8> {
    let value = |byte: u8| match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => 0,
    };
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    for chunk in text.as_bytes().chunks(4) {
        let mut quad = 0u32;
        for (index, byte) in chunk.iter().enumerate() {
            if *byte == b'=' {
                break;
            }
            quad |= (u32::from(value(*byte))) << (18 - 6 * index);
        }
        out.push((quad >> 16) as u8);
        if chunk.len() > 2 && chunk[2] != b'=' {
            out.push((quad >> 8) as u8);
        }
        if chunk.len() > 3 && chunk[3] != b'=' {
            out.push(quad as u8);
        }
    }
    out
}

/// The `data:image/jpeg;base64,` URL a page is handed to the AI step as.
pub(crate) fn jpeg_data_url(jpeg: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", base64(jpeg))
}

/// Bilinear downscale (or identity): the page keeps its aspect and never
/// grows — `scale` is already `min(1, IMAGE_LONG_SIDE / long side)` at the
/// call site, and the canvas smoothing of `imageSmoothingQuality: "high"`
/// is a smooth filter, not a box average.
pub(crate) fn resize(image: &Rgb, target_w: u32, target_h: u32) -> Rgb {
    if image.width == target_w && image.height == target_h {
        return image.clone();
    }
    let mut out = Rgb::new(target_w, target_h);
    for y in 0..target_h {
        let src_y = (y as f64 + 0.5) * image.height as f64 / target_h as f64 - 0.5;
        let y0 = src_y.floor();
        let fy = src_y - y0;
        let y0 = y0.clamp(0.0, image.height as f64 - 1.0) as u32;
        let y1 = (y0 + 1).min(image.height - 1);
        for x in 0..target_w {
            let src_x = (x as f64 + 0.5) * image.width as f64 / target_w as f64 - 0.5;
            let x0 = src_x.floor();
            let fx = src_x - x0;
            let x0 = x0.clamp(0.0, image.width as f64 - 1.0) as u32;
            let x1 = (x0 + 1).min(image.width - 1);
            let mut rgb = [0.0f64; 3];
            for (dx, wx) in [(x0, 1.0 - fx), (x1, fx)] {
                for (dy, wy) in [(y0, 1.0 - fy), (y1, fy)] {
                    let w = wx * wy;
                    let p = image.pixel(dx, dy);
                    for c in 0..3 {
                        rgb[c] += p[c] as f64 * w;
                    }
                }
            }
            out.set_pixel(
                x,
                y,
                [
                    rgb[0].round().clamp(0.0, 255.0) as u8,
                    rgb[1].round().clamp(0.0, 255.0) as u8,
                    rgb[2].round().clamp(0.0, 255.0) as u8,
                ],
            );
        }
    }
    out
}

/// A rectangular crop: the slice of a tall page one JPEG page holds.
pub(crate) fn crop(image: &Rgb, x: u32, y: u32, width: u32, height: u32) -> Rgb {
    let width = width.min(image.width.saturating_sub(x));
    let height = height.min(image.height.saturating_sub(y));
    let mut out = Rgb::new(width, height);
    for row in 0..height {
        let from = (((y + row) as usize) * image.width as usize + x as usize) * 3;
        let to = (row as usize * width as usize) * 3;
        let len = width as usize * 3;
        out.rgb[to..to + len].copy_from_slice(&image.rgb[from..from + len]);
    }
    out
}

/// `imageBlobToJpegPages` from `extract.ts`: decode the upload, refuse
/// anything too small to read, then cut tall images into at most
/// [`MAX_IMAGE_PAGES`] JPEG pages — each on white, never past
/// [`IMAGE_LONG_SIDE`] on its long side.
pub(crate) fn image_pages(bytes: &[u8], kind: &text::Sniffed) -> Result<Vec<String>, ResumeError> {
    let decoded = match kind {
        text::Sniffed::Png => png::decode(bytes),
        text::Sniffed::Jpeg => jpeg::decode(bytes),
        text::Sniffed::Webp => webp::decode(bytes),
        _ => Err(()),
    };
    let image = decoded.map_err(|()| ResumeError::new(ErrorCode::Corrupt, BAD_IMAGE, false))?;

    let width = image.width as usize;
    let height = image.height as usize;
    if width.min(height) < 120 || width * height < 40_000 {
        return Err(ResumeError::new(
            ErrorCode::NoText,
            format!(
                "That image is too small to read ({width}x{height}px). Upload a larger scan or screenshot of your resume."
            ),
            false,
        ));
    }

    let ratio = height as f64 / width as f64;
    let slices = if ratio > 2.0 {
        ((ratio / 1.45).ceil() as usize).clamp(1, MAX_IMAGE_PAGES)
    } else {
        1
    };
    let slice_h = (height as f64 / slices as f64).ceil() as usize;
    let overlap = (slice_h as f64 * 0.03).round() as usize;

    let mut pages = Vec::with_capacity(slices);
    for slice in 0..slices {
        let sy = (slice * slice_h).saturating_sub(overlap);
        let sh = (height - sy).min(slice_h + overlap);
        let scale = (1.0f64).min(IMAGE_LONG_SIDE as f64 / width.max(sh) as f64);
        let target_w = (width as f64 * scale).round().max(1.0) as u32;
        let target_h = (sh as f64 * scale).round().max(1.0) as u32;
        let cropped = crop(&image, 0, sy as u32, width as u32, sh as u32);
        let scaled = resize(&cropped, target_w, target_h);
        let encoded = jpeg::encode(&scaled, IMAGE_JPEG_QUALITY)
            .map_err(|()| ResumeError::new(ErrorCode::Corrupt, BAD_IMAGE, false))?;
        pages.push(jpeg_data_url(&encoded));
    }
    Ok(pages)
}
