//! Screenshots as the AI providers take them: a JPEG, at most 1600 pixels
//! wide, as a data URL.
//!
//! The Electron app takes the picture with `desktopCapturer`, and its
//! renderer scales it to 1600 px and encodes it with
//! `canvas.toDataURL("image/jpeg", 0.82)`. There is no browser here, so this
//! module is the encoder: a baseline JPEG (sequential DCT, 4:2:0, the
//! quantization and Huffman tables of Annex K of the standard), written
//! without a dependency. The picture itself is taken in `cloakiq-win::screen`.

use std::fmt;

/// The width a screenshot is scaled to when it is wider than this.
pub const SCREENSHOT_MAX_WIDTH: u32 = 1600;

/// The JPEG quality the Electron app's renderer ends at.
pub const SCREENSHOT_QUALITY: u8 = 82;

/// The largest picture a JPEG can hold: its size is written in 16 bits.
const JPEG_LIMIT: u32 = 65_535;

/// Why a picture could not be encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageError(String);

impl ImageError {
    fn new(message: String) -> ImageError {
        ImageError(message)
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImageError {}

/// The size a screenshot of a display of this size is sent at: never wider
/// than [`SCREENSHOT_MAX_WIDTH`], and in the same proportion.
pub fn screenshot_size(width: u32, height: u32) -> (u32, u32) {
    let target = width.min(SCREENSHOT_MAX_WIDTH);
    if target == width {
        return (width, height);
    }
    // The renderer rounds to the nearest pixel, and never to none.
    let scaled = (height as f64 * target as f64 / width as f64).round() as u32;
    (target, scaled.max(1))
}

/// A screenshot as the AI gets it: a picture of a display, scaled to at
/// most [`SCREENSHOT_MAX_WIDTH`] pixels wide, encoded as a JPEG and written
/// as a data URL.
pub fn screenshot(width: u32, height: u32, rgb: &[u8]) -> Result<String, ImageError> {
    let (target_width, target_height) = screenshot_size(width, height);
    let scaled = scale_rgb(width, height, rgb, target_width, target_height)?;
    Ok(jpeg_data_url(&encode_jpeg(
        target_width,
        target_height,
        &scaled,
        SCREENSHOT_QUALITY,
    )?))
}

/// Which pixels of a picture of `source` pixels each pixel of a picture of
/// `target` pixels is made of, and how much of each.
struct Taps {
    /// The first source pixel of each run.
    first: Vec<usize>,
    /// Where each run of weights begins in `weights`, and one more.
    start: Vec<usize>,
    weights: Vec<f32>,
}

impl Taps {
    /// The weights are a triangle around the centre of the pixel, as wide
    /// as the gap between source pixels or as one source pixel, whichever
    /// is wider. A picture that is not made smaller is left as it is; one
    /// that is made much smaller is averaged over all the pixels it
    /// covers, so that a thin line is not lost between samples.
    fn new(source: usize, target: usize) -> Taps {
        let step = source as f64 / target as f64;
        let radius = step.max(1.0);
        let mut taps = Taps {
            first: Vec::with_capacity(target),
            start: Vec::with_capacity(target + 1),
            weights: Vec::new(),
        };
        for pixel in 0..target {
            let centre = (pixel as f64 + 0.5) * step - 0.5;
            let first = (centre - radius).ceil().max(0.0) as usize;
            let last = ((centre + radius).floor() as i64).clamp(0, source as i64 - 1) as usize;
            taps.start.push(taps.weights.len());
            let mut total = 0.0;
            for position in first..=last {
                let weight = 1.0 - (position as f64 - centre).abs() / radius;
                if weight > 0.0 {
                    if taps.weights.len() == taps.start[pixel] {
                        // The first pixel that has any of this one.
                        taps.first.push(position);
                    }
                    taps.weights.push(weight as f32);
                    total += weight;
                }
            }
            // A triangle is never more than half a pixel from a pixel, so
            // there is always one with a weight.
            assert!(taps.first.len() > pixel, "a pixel with no weight");
            for weight in &mut taps.weights[taps.start[pixel]..] {
                *weight /= total as f32;
            }
        }
        taps.start.push(taps.weights.len());
        taps
    }

    /// The source pixels of one pixel, each with its weight.
    fn run(&self, pixel: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        let (from, to) = (self.start[pixel], self.start[pixel + 1]);
        (self.first[pixel]..).zip(self.weights[from..to].iter().copied())
    }
}

/// Scales a picture to another size. `rgb` holds one red, green and blue
/// byte per pixel, rows from the top, `width * height * 3` bytes in all.
/// The size it is scaled to may be larger or smaller, in either direction.
pub fn scale_rgb(
    width: u32,
    height: u32,
    rgb: &[u8],
    target_width: u32,
    target_height: u32,
) -> Result<Vec<u8>, ImageError> {
    let expected = width as usize * height as usize * 3;
    if expected == 0 || target_width == 0 || target_height == 0 {
        return Err(ImageError::new(format!(
            "a picture of {width} by {height} cannot be scaled to {target_width} by {target_height}"
        )));
    }
    if rgb.len() != expected {
        return Err(ImageError::new(format!(
            "a picture of {width} by {height} needs {expected} bytes of colour, not {}",
            rgb.len()
        )));
    }
    if (width, height) == (target_width, target_height) {
        return Ok(rgb.to_vec());
    }
    let width = width as usize;
    let height = height as usize;
    let target_width = target_width as usize;
    let target_height = target_height as usize;
    let columns = Taps::new(width, target_width);
    let rows = Taps::new(height, target_height);
    let mut out = vec![0u8; target_width * target_height * 3];
    let mut line = vec![0f32; target_width * 3];
    for (target_row, out_row) in out.chunks_exact_mut(target_width * 3).enumerate() {
        line.fill(0.0);
        for (source_row, weight) in rows.run(target_row) {
            let source = &rgb[source_row * width * 3..(source_row + 1) * width * 3];
            for (target_column, pixel) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let (mut red, mut green, mut blue) = (0f32, 0f32, 0f32);
                for (source_column, weight) in columns.run(target_column) {
                    let at = source_column * 3;
                    red += source[at] as f32 * weight;
                    green += source[at + 1] as f32 * weight;
                    blue += source[at + 2] as f32 * weight;
                }
                pixel[0] += red * weight;
                pixel[1] += green * weight;
                pixel[2] += blue * weight;
            }
        }
        for (slot, value) in out_row.iter_mut().zip(line.iter()) {
            *slot = value.round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(out)
}

/// Encodes a picture as a baseline JPEG. `rgb` holds one red, green and blue
/// byte per pixel, rows from the top, `width * height * 3` bytes in all.
/// `quality` runs from 1 to 100, as in the browser.
pub fn encode_jpeg(
    width: u32,
    height: u32,
    rgb: &[u8],
    quality: u8,
) -> Result<Vec<u8>, ImageError> {
    if width == 0 || height == 0 || width > JPEG_LIMIT || height > JPEG_LIMIT {
        return Err(ImageError::new(format!(
            "a picture of {width} by {height} cannot be encoded"
        )));
    }
    let expected = width as usize * height as usize * 3;
    if rgb.len() != expected {
        return Err(ImageError::new(format!(
            "a picture of {width} by {height} needs {expected} bytes of colour, not {}",
            rgb.len()
        )));
    }
    let quality = quality.clamp(1, 100);
    let luma = scaled_table(&LUMA_QUANTIZATION, quality);
    let chroma = scaled_table(&CHROMA_QUANTIZATION, quality);

    let mut out = Vec::with_capacity(expected / 8);
    out.extend_from_slice(&[0xFF, 0xD8]);
    // The JFIF header every decoder recognises.
    out.extend_from_slice(&[
        0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00,
        0x01, 0x00, 0x00,
    ]);
    segment(&mut out, 0xDB, |out| {
        quantization_table(out, 0, &luma);
        quantization_table(out, 1, &chroma);
    });
    segment(&mut out, 0xC0, |out| {
        out.push(8);
        out.extend_from_slice(&(height as u16).to_be_bytes());
        out.extend_from_slice(&(width as u16).to_be_bytes());
        out.push(3);
        // The components, each with its sampling and its table: the
        // brightness at full size, the two colours at half.
        out.extend_from_slice(&[1, 0x22, 0]);
        out.extend_from_slice(&[2, 0x11, 1]);
        out.extend_from_slice(&[3, 0x11, 1]);
    });
    segment(&mut out, 0xC4, |out| {
        huffman_table(out, 0x00, &DC_LUMA_BITS, &DC_LUMA_VALUES);
        huffman_table(out, 0x10, &AC_LUMA_BITS, &AC_LUMA_VALUES);
        huffman_table(out, 0x01, &DC_CHROMA_BITS, &DC_CHROMA_VALUES);
        huffman_table(out, 0x11, &AC_CHROMA_BITS, &AC_CHROMA_VALUES);
    });
    segment(&mut out, 0xDA, |out| {
        out.push(3);
        out.extend_from_slice(&[1, 0x00]);
        out.extend_from_slice(&[2, 0x11]);
        out.extend_from_slice(&[3, 0x11]);
        // From the first coefficient to the last, in one pass.
        out.extend_from_slice(&[0, 63, 0]);
    });

    let cos = cos_table();
    let dc_luma = Huffman::new(&DC_LUMA_BITS, &DC_LUMA_VALUES);
    let ac_luma = Huffman::new(&AC_LUMA_BITS, &AC_LUMA_VALUES);
    let dc_chroma = Huffman::new(&DC_CHROMA_BITS, &DC_CHROMA_VALUES);
    let ac_chroma = Huffman::new(&AC_CHROMA_BITS, &AC_CHROMA_VALUES);
    let mut writer = BitWriter::new();
    let mut last = [0i32; 3];
    let width = width as usize;
    let height = height as usize;
    let mcus_x = width.div_ceil(16);
    let mcus_y = height.div_ceil(16);
    for my in 0..mcus_y {
        for mx in 0..mcus_x {
            // One 16 by 16 square: the brightness of every pixel, and the
            // two colours of each 2 by 2 square. A square that reaches past
            // the picture repeats its last row and column, as a decoder
            // expects.
            let mut luma_block = [0f32; 256];
            let mut blue_block = [0f32; 64];
            let mut red_block = [0f32; 64];
            for py in 0..16 {
                let sy = (my * 16 + py).min(height - 1);
                for px in 0..16 {
                    let sx = (mx * 16 + px).min(width - 1);
                    let at = (sy * width + sx) * 3;
                    let (r, g, b) = (rgb[at] as f32, rgb[at + 1] as f32, rgb[at + 2] as f32);
                    luma_block[py * 16 + px] = 0.299 * r + 0.587 * g + 0.114 * b;
                    let cell = (py / 2) * 8 + px / 2;
                    blue_block[cell] += (-0.168_736 * r - 0.331_264 * g + 0.5 * b) * 0.25;
                    red_block[cell] += (0.5 * r - 0.418_688 * g - 0.081_312 * b) * 0.25;
                }
            }
            for by in 0..2 {
                for bx in 0..2 {
                    let mut block = [0f32; 64];
                    for row in 0..8 {
                        for col in 0..8 {
                            block[row * 8 + col] =
                                luma_block[(by * 8 + row) * 16 + bx * 8 + col] - 128.0;
                        }
                    }
                    let quantized = quantize(&transform(&block, &cos), &luma);
                    encode_block(&mut writer, &dc_luma, &ac_luma, &quantized, &mut last[0]);
                }
            }
            // The two colours are already what the level shift leaves: a
            // decoder adds 128 to every sample it reads back.
            for (index, plane) in [&blue_block, &red_block].into_iter().enumerate() {
                let quantized = quantize(&transform(plane, &cos), &chroma);
                encode_block(
                    &mut writer,
                    &dc_chroma,
                    &ac_chroma,
                    &quantized,
                    &mut last[1 + index],
                );
            }
        }
    }
    writer.flush();
    out.extend_from_slice(&writer.bytes);
    out.extend_from_slice(&[0xFF, 0xD9]);
    Ok(out)
}

/// The width and height a decoder reads from the start of a JPEG, or `None`
/// when the bytes are not a JPEG with a frame header before the picture.
pub fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return None;
    }
    let mut pos = 2;
    while pos + 4 <= jpeg.len() && jpeg[pos] == 0xFF {
        let marker = jpeg[pos + 1];
        // The start and the end of the picture, and the start of the
        // picture data, carry no size.
        if matches!(marker, 0xD8..=0xDA) {
            return None;
        }
        let length = u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]) as usize;
        // A frame header: how precise the samples are, how high, how wide.
        if (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC {
            // The size is in the bytes from `pos + 5` to `pos + 8`.
            if pos + 9 > jpeg.len() || length < 8 {
                return None;
            }
            let height = u16::from_be_bytes([jpeg[pos + 5], jpeg[pos + 6]]);
            let width = u16::from_be_bytes([jpeg[pos + 7], jpeg[pos + 8]]);
            return Some((u32::from(width), u32::from(height)));
        }
        pos += 2 + length;
    }
    None
}

/// The bytes as a data URL, the form every provider takes a screenshot in.
pub fn jpeg_data_url(jpeg: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", base64(jpeg))
}

/// Bytes as standard base64 with padding, as a `data:` URL carries them.
pub fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bytes = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let bits = (bytes[0] as u32) << 16 | (bytes[1] as u32) << 8 | bytes[2] as u32;
        out.push(ALPHABET[(bits >> 18) as usize & 63] as char);
        out.push(ALPHABET[(bits >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(bits >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[bits as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Writes one marker segment: the marker, its length, and what `body` adds.
fn segment(out: &mut Vec<u8>, marker: u8, body: impl FnOnce(&mut Vec<u8>)) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&[0, 0]);
    let start = out.len();
    body(out);
    let length = (out.len() - start + 2) as u16;
    out[start - 2..start].copy_from_slice(&length.to_be_bytes());
}

/// One table, written in zigzag order: the step of the coefficient at each
/// place of the zigzag walk.
fn quantization_table(out: &mut Vec<u8>, id: u8, table: &[u8; 64]) {
    out.push(id);
    for natural in ORDER {
        out.push(table[natural]);
    }
}

fn huffman_table(out: &mut Vec<u8>, class_and_id: u8, bits: &[u8; 16], values: &[u8]) {
    out.push(class_and_id);
    out.extend_from_slice(bits);
    out.extend_from_slice(values);
}

/// The tables of Annex K, scaled the way every JPEG library scales them.
fn scaled_table(base: &[u8; 64], quality: u8) -> [u8; 64] {
    let scale = if quality < 50 {
        5000 / quality as u32
    } else {
        200 - 2 * quality as u32
    };
    let mut table = [0u8; 64];
    for (slot, value) in table.iter_mut().zip(base.iter()) {
        *slot = ((*value as u32 * scale + 50) / 100).clamp(1, 255) as u8;
    }
    table
}

/// `COS[u][x]`: half of the DCT's basis function, the factor of a half for
/// the first one included.
fn cos_table() -> [[f32; 8]; 8] {
    let mut table = [[0f32; 8]; 8];
    for (u, row) in table.iter_mut().enumerate() {
        let first = if u == 0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else {
            1.0
        };
        for (x, slot) in row.iter_mut().enumerate() {
            let angle = (2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0;
            *slot = (0.5 * first * angle.cos()) as f32;
        }
    }
    table
}

/// The forward DCT of one block: `F = C f Cᵀ`.
fn transform(block: &[f32; 64], cos: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut rows = [0f32; 64];
    for y in 0..8 {
        for (u, row) in cos.iter().enumerate() {
            let mut sum = 0f32;
            for x in 0..8 {
                sum += block[y * 8 + x] * row[x];
            }
            rows[y * 8 + u] = sum;
        }
    }
    let mut out = [0f32; 64];
    for (v, row) in cos.iter().enumerate() {
        for u in 0..8 {
            let mut sum = 0f32;
            for y in 0..8 {
                sum += rows[y * 8 + u] * row[y];
            }
            out[v * 8 + u] = sum;
        }
    }
    out
}

/// The block's coefficients divided by the table and rounded, in the order
/// they are written.
fn quantize(coefficients: &[f32; 64], table: &[u8; 64]) -> [i32; 64] {
    let mut out = [0i32; 64];
    for (slot, natural) in out.iter_mut().zip(ORDER.iter()) {
        *slot = (coefficients[*natural] / table[*natural] as f32).round() as i32;
    }
    out
}

/// Writes one block: the difference from the last block's first
/// coefficient, then each coefficient that is not zero with the zeros
/// before it.
///
/// The tables of the standard have a code for a first coefficient of up
/// to eleven bits and for the others of up to ten. A picture of bytes
/// never needs more, whatever the quality: no coefficient of a block of
/// values from -128 to 127 is further than 1020 from zero.
fn encode_block(
    writer: &mut BitWriter,
    dc: &Huffman,
    ac: &Huffman,
    coefficients: &[i32; 64],
    last: &mut i32,
) {
    let difference = coefficients[0] - *last;
    *last = coefficients[0];
    let size = magnitude(difference);
    writer.write(dc.code(size), dc.length(size));
    writer.write(low_bits(difference, size), size);

    let mut zeros = 0u32;
    for &value in &coefficients[1..] {
        if value == 0 {
            zeros += 1;
            continue;
        }
        // Runs of sixteen zeros or more have a code of their own.
        while zeros >= 16 {
            writer.write(ac.code(0xF0), ac.length(0xF0));
            zeros -= 16;
        }
        let size = magnitude(value);
        let symbol = (zeros << 4) | size;
        writer.write(ac.code(symbol), ac.length(symbol));
        writer.write(low_bits(value, size), size);
        zeros = 0;
    }
    if zeros > 0 {
        // The end of the block.
        writer.write(ac.code(0), ac.length(0));
    }
}

/// How many bits a coefficient takes, without its sign.
fn magnitude(value: i32) -> u32 {
    u32::BITS - value.unsigned_abs().leading_zeros()
}

/// The low bits of a coefficient as they are written: a negative number is
/// the complement of its size.
fn low_bits(value: i32, size: u32) -> u32 {
    if value < 0 {
        (value - 1) as u32 & ((1u32 << size) - 1)
    } else {
        value as u32
    }
}

/// A canonical Huffman code: which bits each symbol has, and how many.
struct Huffman {
    codes: [u16; 256],
    lengths: [u8; 256],
}

impl Huffman {
    /// `bits` says how many codes have each length from 1 to 16, and
    /// `values` lists the symbols in that order.
    fn new(bits: &[u8; 16], values: &[u8]) -> Huffman {
        assert_eq!(
            bits.iter().map(|count| *count as usize).sum::<usize>(),
            values.len(),
            "every code in the table has a symbol"
        );
        let mut table = Huffman {
            codes: [0; 256],
            lengths: [0; 256],
        };
        let mut code = 0u16;
        let mut next = 0;
        for length in 1..=16u8 {
            for _ in 0..bits[length as usize - 1] {
                table.codes[values[next] as usize] = code;
                table.lengths[values[next] as usize] = length;
                code += 1;
                next += 1;
            }
            code <<= 1;
        }
        table
    }

    fn code(&self, symbol: u32) -> u32 {
        self.codes[symbol as usize] as u32
    }

    fn length(&self, symbol: u32) -> u32 {
        self.lengths[symbol as usize] as u32
    }
}

/// The entropy-coded part of a JPEG: bits from the most significant end,
/// and a zero after every byte of ones so that it is not read as a marker.
struct BitWriter {
    bytes: Vec<u8>,
    bits: u32,
    count: u32,
}

impl BitWriter {
    fn new() -> BitWriter {
        BitWriter {
            bytes: Vec::new(),
            bits: 0,
            count: 0,
        }
    }

    fn write(&mut self, value: u32, length: u32) {
        for shift in (0..length).rev() {
            self.bits = (self.bits << 1) | ((value >> shift) & 1);
            self.count += 1;
            if self.count == 8 {
                let byte = self.bits as u8;
                self.bytes.push(byte);
                if byte == 0xFF {
                    self.bytes.push(0);
                }
                self.bits = 0;
                self.count = 0;
            }
        }
    }

    /// Fills the last byte with ones, as the standard asks.
    fn flush(&mut self) {
        while self.count != 0 {
            self.write(1, 1);
        }
    }
}

/// For each position in a block, its place in the zigzag order.
const ZIGZAG: [usize; 64] = [
    0, 1, 5, 6, 14, 15, 27, 28, //
    2, 4, 7, 13, 16, 26, 29, 42, //
    3, 8, 12, 17, 25, 30, 41, 43, //
    9, 11, 18, 24, 31, 40, 44, 53, //
    10, 19, 23, 32, 39, 45, 52, 54, //
    20, 22, 33, 38, 46, 51, 55, 60, //
    21, 34, 37, 47, 50, 56, 59, 61, //
    35, 36, 48, 49, 57, 58, 62, 63,
];

/// The other way round: for each place in the zigzag order, the position
/// in the block.
const ORDER: [usize; 64] = {
    let mut order = [0usize; 64];
    let mut position = 0;
    while position < 64 {
        order[ZIGZAG[position]] = position;
        position += 1;
    }
    order
};

/// Table K.1 of the standard: the brightness of a block.
const LUMA_QUANTIZATION: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, //
    12, 12, 14, 19, 26, 58, 60, 55, //
    14, 13, 16, 24, 40, 57, 69, 56, //
    14, 17, 22, 29, 51, 87, 80, 62, //
    18, 22, 37, 56, 68, 109, 103, 77, //
    24, 35, 55, 64, 81, 104, 113, 92, //
    49, 64, 78, 87, 103, 121, 120, 101, //
    72, 92, 95, 98, 112, 100, 103, 99,
];

/// Table K.2: the colours of a block.
const CHROMA_QUANTIZATION: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, //
    18, 21, 26, 66, 99, 99, 99, 99, //
    24, 26, 56, 99, 99, 99, 99, 99, //
    47, 66, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99,
];

/// Table K.3: the first coefficient of a brightness block.
const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_LUMA_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// Table K.4: the first coefficient of a colour block.
const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_CHROMA_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// Table K.5: the other coefficients of a brightness block.
const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
const AC_LUMA_VALUES: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7,
    0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5,
    0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2,
    0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8,
    0xF9, 0xFA,
];

/// Table K.6: the other coefficients of a colour block.
const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHROMA_VALUES: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52, 0xF0,
    0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19, 0x1A, 0x26,
    0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5,
    0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3,
    0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA,
    0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8,
    0xF9, 0xFA,
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with what a screen has: flat panels of colour, text as
    /// dark lines on a light page, and a gradient. Nothing here changes
    /// colour from one pixel to the next, which half-size colour cannot
    /// follow.
    fn scene(width: usize, height: usize) -> Vec<u8> {
        let mut rgb = vec![0u8; width * height * 3];
        for y in 0..height {
            for x in 0..width {
                let at = (y * width + x) * 3;
                let (r, g, b) = match (x * 4 / width.max(1), y * 3 / height.max(1)) {
                    // A page of text: lines of dark grey.
                    (0, _) if x % 7 < 2 && y % 5 == 2 => (30, 30, 30),
                    (0, _) => (240, 240, 240),
                    (1, 0) => (200, 30, 30),
                    (1, 1) => (20, 160, 60),
                    (1, _) => (30, 60, 200),
                    (2, 0) => (250, 250, 250),
                    (2, 1) => (40, 40, 40),
                    (2, _) => (128, 128, (x * 255 / width.max(1)) as u8),
                    _ => (
                        (x * 255 / width.max(1)) as u8,
                        (y * 255 / height.max(1)) as u8,
                        90,
                    ),
                };
                rgb[at] = r;
                rgb[at + 1] = g;
                rgb[at + 2] = b;
            }
        }
        rgb
    }

    /// The bytes of a base64 string, as a decoder reads them.
    fn unbase64(text: &str) -> Vec<u8> {
        fn sextet(byte: u8) -> u8 {
            match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                // The padding at the end stands for nothing.
                b'=' => 0,
                other => panic!("not base64: {other}"),
            }
        }
        let mut out = Vec::new();
        for four in text.as_bytes().as_chunks::<4>().0 {
            let bits = (sextet(four[0]) as u32) << 18
                | (sextet(four[1]) as u32) << 12
                | (sextet(four[2]) as u32) << 6
                | sextet(four[3]) as u32;
            out.push((bits >> 16) as u8);
            if four[2] != b'=' {
                out.push((bits >> 8) as u8);
            }
            if four[3] != b'=' {
                out.push(bits as u8);
            }
        }
        out
    }

    fn flat(width: usize, height: usize, colour: [u8; 3]) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(width * height * 3);
        for _ in 0..width * height {
            rgb.extend_from_slice(&colour);
        }
        rgb
    }

    /// The mean difference between two pictures, per channel, in levels.
    fn mean_error(one: &[u8], other: &[u8]) -> f64 {
        assert_eq!(one.len(), other.len());
        let total: u64 = one
            .iter()
            .zip(other.iter())
            .map(|(a, b)| (*a as i64 - *b as i64).unsigned_abs())
            .sum();
        total as f64 / one.len() as f64
    }

    /// A picture read back from a baseline JPEG.
    struct Decoded {
        width: usize,
        height: usize,
        rgb: Vec<u8>,
    }

    /// Reads a baseline JPEG far enough to compare it with what went in.
    /// The tables come from the stream, as they do for any decoder.
    fn decode(data: &[u8]) -> Decoded {
        assert_eq!(&data[..2], &[0xFF, 0xD8], "a JPEG starts with SOI");
        let mut pos = 2;
        let mut quant = [[0u16; 64]; 2];
        let mut tables: [Option<Huffman>; 4] = [None, None, None, None];
        let (mut width, mut height) = (0usize, 0usize);
        loop {
            assert_eq!(data[pos], 0xFF, "a marker at byte {pos}");
            let marker = data[pos + 1];
            pos += 2;
            assert_ne!(marker, 0xD9, "the scan was never found");
            let length = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
            let body = &data[pos + 2..pos + length];
            pos += length;
            match marker {
                0xC0 => {
                    assert_eq!(body[0], 8, "eight bits per sample");
                    height = u16::from_be_bytes([body[1], body[2]]) as usize;
                    width = u16::from_be_bytes([body[3], body[4]]) as usize;
                    // The brightness at full size, the colours at half.
                    assert_eq!(body[5..], [3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
                }
                0xC4 => {
                    let mut at = 0;
                    while at < body.len() {
                        let slot =
                            (body[at] & 15) as usize + if body[at] & 0x10 != 0 { 2 } else { 0 };
                        let bits: [u8; 16] = body[at + 1..at + 17].try_into().expect("16 counts");
                        let count: usize = bits.iter().map(|count| *count as usize).sum();
                        tables[slot] = Some(Huffman::new(&bits, &body[at + 17..at + 17 + count]));
                        at += 17 + count;
                    }
                }
                0xDB => {
                    let mut at = 0;
                    while at < body.len() {
                        let id = (body[at] & 15) as usize;
                        for (k, natural) in ORDER.iter().enumerate() {
                            quant[id][*natural] = body[at + 1 + k] as u16;
                        }
                        at += 65;
                    }
                }
                0xDA => {
                    assert_eq!(body[..], [3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);
                    return decode_scan(data, pos, width, height, &quant, &tables);
                }
                // The JFIF header says what it says; nothing else is here.
                0xE0 => assert_eq!(&body[..5], b"JFIF\0"),
                other => panic!("a marker this decoder does not know: {other:#04x}"),
            }
        }
    }

    fn decode_scan(
        data: &[u8],
        pos: usize,
        width: usize,
        height: usize,
        quant: &[[u16; 64]; 2],
        tables: &[Option<Huffman>; 4],
    ) -> Decoded {
        let mcus_x = width.div_ceil(16);
        let mcus_y = height.div_ceil(16);
        let mut planes = [
            vec![0f32; mcus_x * 16 * mcus_y * 16],
            vec![0f32; mcus_x * 8 * mcus_y * 8],
            vec![0f32; mcus_x * 8 * mcus_y * 8],
        ];
        let mut last = [0i32; 3];
        let cos = cos_table();
        let mut reader = Reader {
            data,
            pos,
            byte: 0,
            left: 0,
        };
        for my in 0..mcus_y {
            for mx in 0..mcus_x {
                for (index, plane) in planes.iter_mut().enumerate() {
                    // The brightness has a table of its own; both colours
                    // share the other.
                    let table = &quant[if index == 0 { 0 } else { 1 }];
                    let blocks = if index == 0 { 2 } else { 1 };
                    let stride = if index == 0 { mcus_x * 16 } else { mcus_x * 8 };
                    let dc = tables[if index == 0 { 0 } else { 1 }]
                        .as_ref()
                        .expect("a DC table");
                    let ac = tables[if index == 0 { 2 } else { 3 }]
                        .as_ref()
                        .expect("an AC table");
                    for by in 0..blocks {
                        for bx in 0..blocks {
                            let mut coefficients = [0i32; 64];
                            let size = reader.symbol(dc);
                            last[index] += reader.value(size);
                            coefficients[0] = last[index];
                            let mut k = 1;
                            while k < 64 {
                                let symbol = reader.symbol(ac);
                                let (run, size) = ((symbol >> 4) as usize, symbol & 15);
                                if size == 0 {
                                    if run == 15 {
                                        k += 16;
                                        continue;
                                    }
                                    break;
                                }
                                k += run;
                                assert!(k < 64, "a coefficient past the end of the block");
                                coefficients[k] = reader.value(size);
                                k += 1;
                            }
                            let mut block = [0f32; 64];
                            for (k, natural) in ORDER.iter().enumerate() {
                                block[*natural] = coefficients[k] as f32 * table[*natural] as f32;
                            }
                            let pixels = inverse(&block, &cos);
                            let (ox, oy) = if index == 0 {
                                (mx * 16 + bx * 8, my * 16 + by * 8)
                            } else {
                                (mx * 8 + bx * 8, my * 8 + by * 8)
                            };
                            for row in 0..8 {
                                for col in 0..8 {
                                    plane[(oy + row) * stride + ox + col] =
                                        pixels[row * 8 + col] + 128.0;
                                }
                            }
                        }
                    }
                }
            }
        }
        // What is left is the end of the picture, and nothing else.
        assert_eq!(&data[reader.pos..], &[0xFF, 0xD9]);
        let mut rgb = vec![0u8; width * height * 3];
        for y in 0..height {
            for x in 0..width {
                // Each plane holds what a decoder gets back: the
                // brightness, and the two colours with 128 added, each half
                // the size of the picture.
                let luma = planes[0][y * mcus_x * 16 + x];
                let blue = planes[1][(y / 2) * mcus_x * 8 + x / 2] - 128.0;
                let red = planes[2][(y / 2) * mcus_x * 8 + x / 2] - 128.0;
                let at = (y * width + x) * 3;
                rgb[at] = channel(luma + 1.402 * red);
                rgb[at + 1] = channel(luma - 0.344_136 * blue - 0.714_136 * red);
                rgb[at + 2] = channel(luma + 1.772 * blue);
            }
        }
        Decoded { width, height, rgb }
    }

    fn channel(value: f32) -> u8 {
        value.round().clamp(0.0, 255.0) as u8
    }

    /// The inverse DCT: `f = Cᵀ F C`.
    fn inverse(block: &[f32; 64], cos: &[[f32; 8]; 8]) -> [f32; 64] {
        let mut rows = [0f32; 64];
        for v in 0..8 {
            for x in 0..8 {
                let mut sum = 0f32;
                for (u, row) in cos.iter().enumerate() {
                    sum += block[v * 8 + u] * row[x];
                }
                rows[v * 8 + x] = sum;
            }
        }
        let mut out = [0f32; 64];
        for y in 0..8 {
            for x in 0..8 {
                let mut sum = 0f32;
                for (v, row) in cos.iter().enumerate() {
                    sum += rows[v * 8 + x] * row[y];
                }
                out[y * 8 + x] = sum;
            }
        }
        out
    }

    /// The entropy-coded data: bits from the most significant end, with a
    /// zero after every byte of ones.
    struct Reader<'a> {
        data: &'a [u8],
        pos: usize,
        byte: u32,
        left: u32,
    }

    impl Reader<'_> {
        fn bit(&mut self) -> u32 {
            if self.left == 0 {
                let byte = self.data[self.pos];
                self.pos += 1;
                if byte == 0xFF {
                    assert_eq!(
                        self.data[self.pos], 0,
                        "a stuffed zero after a byte of ones"
                    );
                    self.pos += 1;
                }
                self.byte = byte as u32;
                self.left = 8;
            }
            self.left -= 1;
            (self.byte >> self.left) & 1
        }

        fn bits(&mut self, count: u32) -> u32 {
            let mut value = 0;
            for _ in 0..count {
                value = (value << 1) | self.bit();
            }
            value
        }

        fn symbol(&mut self, table: &Huffman) -> u32 {
            let mut code = 0u32;
            for length in 1..=16u32 {
                code = (code << 1) | self.bit();
                for symbol in 0..256u32 {
                    if table.length(symbol) == length && table.code(symbol) == code {
                        return symbol;
                    }
                }
            }
            panic!("bits that are in no code");
        }

        fn value(&mut self, size: u32) -> i32 {
            if size == 0 {
                return 0;
            }
            let bits = self.bits(size) as i32;
            if bits < (1 << (size - 1)) {
                bits - (1 << size) + 1
            } else {
                bits
            }
        }
    }

    #[test]
    fn a_screenshot_is_never_wider_than_sixteen_hundred() {
        assert_eq!(screenshot_size(1920, 1080), (1600, 900));
        assert_eq!(screenshot_size(3840, 2160), (1600, 900));
        // A display that is not wider than that is left alone.
        assert_eq!(screenshot_size(1366, 768), (1366, 768));
        assert_eq!(screenshot_size(1280, 720), (1280, 720));
        assert_eq!(screenshot_size(1600, 1200), (1600, 1200));
        assert_eq!(screenshot_size(1000, 1000), (1000, 1000));
        assert_eq!(screenshot_size(1, 1), (1, 1));
        // A display wider than it is tall keeps its proportion.
        assert_eq!(screenshot_size(2560, 1080), (1600, 675));
        // Never no pixels.
        assert_eq!(screenshot_size(4000, 1), (1600, 1));
    }

    #[test]
    fn bytes_become_base64_with_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xFF, 0xFE, 0xFD]), "//79");
        let url = jpeg_data_url(&[0xFF, 0xD8, 0xFF, 0xD9]);
        assert_eq!(url, "data:image/jpeg;base64,/9j/2Q==");
    }

    #[test]
    fn the_weights_of_a_pixel_add_up_to_all_of_it() {
        // A picture that is not scaled: every pixel is itself.
        let same = Taps::new(5, 5);
        for pixel in 0..5 {
            assert_eq!(same.run(pixel).collect::<Vec<_>>(), vec![(pixel, 1.0)]);
        }
        for (source, target) in [(8, 4), (400, 100), (3, 7), (1920, 1600), (7, 1)] {
            let taps = Taps::new(source, target);
            assert_eq!(taps.first.len(), target);
            assert_eq!(taps.start.len(), target + 1);
            for pixel in 0..target {
                let run: Vec<_> = taps.run(pixel).collect();
                assert!(!run.is_empty(), "{source} to {target}, pixel {pixel}");
                let mut total = 0.0;
                for (position, weight) in &run {
                    assert!(*position < source, "{source} to {target}: {position}");
                    assert!(*weight > 0.0 && *weight <= 1.0);
                    total += weight;
                }
                assert!((total - 1.0).abs() < 1e-5, "{source} to {target}: {total}");
                // The run is in order, and never reaches past the picture.
                assert!(run.windows(2).all(|pair| pair[0].0 < pair[1].0));
                assert!(run.last().expect("a weight").0 < source);
            }
        }
    }

    #[test]
    fn a_picture_scaled_to_its_own_size_is_itself() {
        let rgb = scene(12, 7);
        assert_eq!(scale_rgb(12, 7, &rgb, 12, 7).expect("scaled"), rgb);
    }

    #[test]
    fn scaling_averages_what_a_pixel_covers() {
        // Black and white from one pixel to the next, made half as wide
        // and half as high: every pixel is the mean of four, all the same.
        let mut rgb = Vec::new();
        for y in 0..8 {
            for x in 0..8 {
                let level = if (x + y) % 2 == 0 { 0 } else { 255 };
                rgb.extend_from_slice(&[level, level, level]);
            }
        }
        let scaled = scale_rgb(8, 8, &rgb, 4, 4).expect("scaled");
        assert_eq!(scaled.len(), 4 * 4 * 3);
        for (at, level) in scaled.iter().enumerate() {
            let (x, y) = ((at / 3) % 4, (at / 3) / 4);
            // In the middle every pixel is the mean of four, which is
            // 127.5. On the edge the triangle reaches past the picture and
            // is cut short, so the mean is a little off.
            let expected = if (1..3).contains(&x) && (1..3).contains(&y) {
                (127..=128).contains(level)
            } else {
                (*level as i32 - 128).abs() <= 8
            };
            assert!(expected, "{x},{y}: {level} in {scaled:?}");
        }
    }

    #[test]
    fn scaling_keeps_flat_areas_and_blends_edges() {
        // White on the left, black on the right, half as wide.
        let mut rgb = Vec::new();
        for _ in 0..8 {
            for x in 0..16 {
                let level = if x < 8 { 255 } else { 0 };
                rgb.extend_from_slice(&[level, level, level]);
            }
        }
        let scaled = scale_rgb(16, 8, &rgb, 8, 8).expect("scaled");
        // The red of the eight pixels of the first row, and of each row.
        let row: Vec<u8> = scaled.iter().step_by(3).take(8).copied().collect();
        assert_eq!(&row[..3], &[255, 255, 255], "{row:?}");
        assert_eq!(&row[5..], &[0, 0, 0], "{row:?}");
        // The middle is a slope from white to black, never brighter than
        // what is before it or darker than what is after it.
        for pair in row.windows(2) {
            assert!(pair[0] >= pair[1], "{row:?}");
        }
        assert!(row[3] > 0 && row[3] < 255, "{row:?}");
        assert!(row[4] > 0 && row[4] < 255, "{row:?}");
        // Every row is the same row.
        for y in 1..8 {
            let other: Vec<u8> = scaled[y * 24..(y + 1) * 24]
                .iter()
                .step_by(3)
                .copied()
                .collect();
            assert_eq!(other, row);
        }
    }

    #[test]
    fn a_line_thinner_than_the_gap_between_pixels_survives() {
        // A screen four times as wide as the picture it is sent as, with
        // text two pixels wide: 3,840 pixels become 960, so the gap between
        // the pixels that are kept is four. Taking every fourth pixel would
        // step over the lines; averaging does not lose them.
        let width = 400;
        let height = 32;
        let mut rgb = vec![255u8; width * height * 3];
        for y in 0..height {
            for x in (5..width).step_by(20) {
                for dx in 0..2 {
                    let at = (y * width + x + dx) * 3;
                    rgb[at] = 0;
                    rgb[at + 1] = 0;
                    rgb[at + 2] = 0;
                }
            }
        }
        let scaled = scale_rgb(width as u32, height as u32, &rgb, 100, 32).expect("scaled");
        let row: Vec<u8> = scaled.iter().step_by(3).take(100).copied().collect();
        for line in 0..19 {
            // A line two pixels wide is half as wide as a pixel here, so
            // it comes out as a grey no lighter than 160.
            let at = 1 + 5 * line;
            assert!(row[at] < 160, "line {line} at {at}: {} in {row:?}", row[at]);
            // And the page between two lines is as white as it was.
            assert_eq!(row[at + 2], 255, "line {line}: {row:?}");
        }
        // Every row is the same row.
        for y in 1..32 {
            let other: Vec<u8> = scaled[y * 300..(y + 1) * 300]
                .iter()
                .step_by(3)
                .copied()
                .collect();
            assert_eq!(other, row);
        }
    }

    #[test]
    fn a_picture_that_cannot_be_scaled_is_refused() {
        let rgb = vec![0u8; 12];
        for (width, height, target_width, target_height) in
            [(0, 4, 2, 2), (4, 0, 2, 2), (4, 4, 0, 2), (4, 4, 2, 0)]
        {
            let error =
                scale_rgb(width, height, &[], target_width, target_height).expect_err("no size");
            assert!(error.to_string().contains("cannot be scaled"), "{error}");
        }
        let error = scale_rgb(2, 1, &rgb, 1, 1).expect_err("too many bytes");
        assert!(error.to_string().contains("needs 6 bytes"), "{error}");
        let error = scale_rgb(4, 4, &rgb, 2, 2).expect_err("too few bytes");
        assert!(error.to_string().contains("not 12"), "{error}");
    }

    #[test]
    fn a_screenshot_is_a_jpeg_data_url_of_the_right_size() {
        assert_eq!(
            jpeg_size(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8, 0, 1, 0, 1, 0]),
            Some((1, 1))
        );
        // A display wider than 1600 is made 1600 wide, in proportion.
        let url = screenshot(1920, 1080, &scene(1920, 1080)).expect("a screenshot");
        assert!(url.starts_with("data:image/jpeg;base64,/9j/"), "{url:.40}");
        let body = &url["data:image/jpeg;base64,".len()..];
        assert_eq!(body.len() % 4, 0, "base64 comes in fours");
        let jpeg = unbase64(body);
        assert_eq!(jpeg_size(&jpeg), Some((1600, 900)));
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]);
        // A display that is not wider is left as it is.
        let url = screenshot(64, 48, &scene(64, 48)).expect("a screenshot");
        let jpeg = unbase64(&url["data:image/jpeg;base64,".len()..]);
        assert_eq!(jpeg_size(&jpeg), Some((64, 48)));
        let error = screenshot(0, 0, &[]).expect_err("no picture");
        assert!(error.to_string().contains("cannot be scaled"), "{error}");
    }

    #[test]
    fn the_size_of_a_picture_is_read_from_its_frame_header() {
        let jpeg = encode_jpeg(5, 3, &flat(5, 3, [1, 2, 3]), 82).expect("a JPEG");
        assert_eq!(jpeg_size(&jpeg), Some((5, 3)));
        // The header of a picture is found wherever it is.
        let mut moved = vec![0xFF, 0xD8, 0xFF, 0xE1, 0, 6, 1, 2, 3, 4];
        moved.extend_from_slice(&jpeg[2..]);
        assert_eq!(jpeg_size(&moved), Some((5, 3)));
        // What is not a JPEG has no size.
        assert_eq!(jpeg_size(b""), None);
        assert_eq!(jpeg_size(b"not a picture"), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8]), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8, 0xFF, 0xD9]), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 8, 1, 2, 3, 4]), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8, 0]), None);
        assert_eq!(
            jpeg_size(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8, 0, 1, 0]),
            None
        );
        // A header that ends with its last byte is whole.
        assert_eq!(
            jpeg_size(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8, 0, 2, 0, 3]),
            Some((3, 2))
        );
        // A table is not a frame.
        assert_eq!(
            jpeg_size(&[0xFF, 0xD8, 0xFF, 0xC4, 0, 11, 8, 0, 1, 0, 1, 0]),
            None
        );
        assert_eq!(
            jpeg_size(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 4, 8, 0, 1, 0, 1, 0]),
            None
        );
    }

    #[test]
    fn a_picture_that_is_not_one_is_refused() {
        let error = encode_jpeg(0, 10, &[], 82).expect_err("no width");
        assert!(error.to_string().contains("0 by 10"), "{error}");
        let error = encode_jpeg(10, 0, &[], 82).expect_err("no height");
        assert!(error.to_string().contains("10 by 0"), "{error}");
        let error = encode_jpeg(70_000, 1, &[], 82).expect_err("too wide");
        assert!(error.to_string().contains("70000 by 1"), "{error}");
        let error = encode_jpeg(2, 2, &[0; 11], 82).expect_err("too few bytes");
        assert!(error.to_string().contains("needs 12 bytes"), "{error}");
        let error = encode_jpeg(2, 2, &[0; 13], 82).expect_err("too many bytes");
        assert!(error.to_string().contains("not 13"), "{error}");
        assert!(encode_jpeg(1, 1, &[1, 2, 3], 82).is_ok());
    }

    #[test]
    fn the_zigzag_walks_the_block_the_way_the_standard_says() {
        // From the top left corner, then up and down the diagonals.
        let mut seen = [false; 64];
        for (k, position) in ORDER.iter().enumerate() {
            assert_eq!(ZIGZAG[*position], k);
            seen[*position] = true;
        }
        assert!(seen.iter().all(|seen| *seen));
        assert_eq!(&ORDER[..10], &[0, 1, 8, 16, 9, 2, 3, 10, 17, 24]);
        assert_eq!(ORDER[63], 63);
        assert_eq!(ORDER[62], 62);
        assert_eq!(ORDER[61], 55);
    }

    #[test]
    fn the_tables_of_the_standard_are_the_ones_the_encoder_writes() {
        for (bits, values) in [
            (&DC_LUMA_BITS, &DC_LUMA_VALUES[..]),
            (&DC_CHROMA_BITS, &DC_CHROMA_VALUES[..]),
            (&AC_LUMA_BITS, &AC_LUMA_VALUES[..]),
            (&AC_CHROMA_BITS, &AC_CHROMA_VALUES[..]),
        ] {
            assert_eq!(
                bits.iter().map(|count| *count as usize).sum::<usize>(),
                values.len()
            );
            // No symbol twice, and no code longer than the table says.
            let mut used = [false; 256];
            for value in values {
                assert!(!used[*value as usize], "{value:#04x} twice");
                used[*value as usize] = true;
            }
            let table = Huffman::new(bits, values);
            // A prefix code never uses more than the whole space.
            let space: f64 = (0..256)
                .filter(|symbol| table.length(*symbol) > 0)
                .map(|symbol| 2f64.powi(-(table.length(symbol) as i32)))
                .sum();
            assert!(space <= 1.0, "{space}");
        }
        // A quality of 50 leaves the tables as they are, and a higher
        // quality makes every step smaller.
        assert_eq!(scaled_table(&LUMA_QUANTIZATION, 50), LUMA_QUANTIZATION);
        assert_eq!(scaled_table(&CHROMA_QUANTIZATION, 50), CHROMA_QUANTIZATION);
        for (base, low, high) in [
            (
                &LUMA_QUANTIZATION,
                scaled_table(&LUMA_QUANTIZATION, 20),
                scaled_table(&LUMA_QUANTIZATION, 90),
            ),
            (
                &CHROMA_QUANTIZATION,
                scaled_table(&CHROMA_QUANTIZATION, 20),
                scaled_table(&CHROMA_QUANTIZATION, 90),
            ),
        ] {
            for at in 0..64 {
                assert!(low[at] >= base[at], "{at}");
                assert!(high[at] <= base[at], "{at}");
                assert!(low[at] >= 1 && high[at] >= 1, "{at}");
            }
        }
    }

    #[test]
    fn a_coefficient_is_written_with_its_size_and_its_low_bits() {
        assert_eq!(magnitude(0), 0);
        assert_eq!(magnitude(1), 1);
        assert_eq!(magnitude(-1), 1);
        assert_eq!(magnitude(2), 2);
        assert_eq!(magnitude(-3), 2);
        assert_eq!(magnitude(4), 3);
        assert_eq!(magnitude(2047), 11);
        assert_eq!(magnitude(-1024), 11);
        assert_eq!(low_bits(5, 3), 5);
        assert_eq!(low_bits(-1, 1), 0);
        assert_eq!(low_bits(-2, 2), 1);
        assert_eq!(low_bits(-3, 2), 0);
        assert_eq!(low_bits(-4, 3), 3);
    }

    #[test]
    fn the_transform_and_its_inverse_give_the_block_back() {
        let cos = cos_table();
        let mut block = [0f32; 64];
        for (at, slot) in block.iter_mut().enumerate() {
            *slot = ((at * 37 % 64) as f32) - 32.0;
        }
        let back = inverse(&transform(&block, &cos), &cos);
        for (at, (one, other)) in block.iter().zip(back.iter()).enumerate() {
            assert!((one - other).abs() < 1e-3, "{at}: {one} and {other}");
        }
        // A flat block has one coefficient, the sum over the row and
        // column of the first basis function.
        let flat = [10f32; 64];
        let transformed = transform(&flat, &cos);
        assert!((transformed[0] - 80.0).abs() < 1e-3);
        assert!(transformed[1..].iter().all(|value| value.abs() < 1e-3));
    }

    #[test]
    fn a_flat_picture_comes_back_the_colour_it_went_in() {
        for colour in [
            [0, 0, 0],
            [255, 255, 255],
            [200, 30, 30],
            [20, 160, 60],
            [30, 60, 200],
        ] {
            let rgb = flat(48, 32, colour);
            let jpeg = encode_jpeg(48, 32, &rgb, SCREENSHOT_QUALITY).expect("a JPEG");
            let decoded = decode(&jpeg);
            assert_eq!((decoded.width, decoded.height), (48, 32));
            for (at, (one, other)) in rgb.iter().zip(decoded.rgb.iter()).enumerate() {
                let difference = (*one as i32 - *other as i32).abs();
                assert!(difference <= 3, "{colour:?} at {at}: {one} and {other}");
            }
        }
    }

    #[test]
    fn a_picture_comes_back_as_what_was_put_in() {
        for (width, height) in [(64, 48), (160, 90)] {
            let rgb = scene(width, height);
            let jpeg =
                encode_jpeg(width as u32, height as u32, &rgb, SCREENSHOT_QUALITY).expect("a JPEG");
            let decoded = decode(&jpeg);
            assert_eq!((decoded.width, decoded.height), (width, height));
            // Under three levels in three hundred, on average. The colour
            // of a picture is kept at half its size, so a pixel next to an
            // edge of colour is shared with its neighbours.
            let error = mean_error(&rgb, &decoded.rgb);
            assert!(error < 3.0, "{width} by {height}: {error}");
        }
    }

    #[test]
    fn a_picture_whose_sides_are_not_multiples_of_the_block_is_padded() {
        // A block is 16 pixels wide and 16 high, and the colour of a block
        // 8. What is left over is filled by repeating the last row and
        // column, and comes back as nothing at all.
        for (width, height) in [(1, 1), (17, 9), (5, 31), (31, 5), (33, 33)] {
            let rgb = scene(width, height);
            let jpeg =
                encode_jpeg(width as u32, height as u32, &rgb, SCREENSHOT_QUALITY).expect("a JPEG");
            let decoded = decode(&jpeg);
            assert_eq!((decoded.width, decoded.height), (width, height));
            assert_eq!(decoded.rgb.len(), width * height * 3);
            // So small a picture is mostly edges of colour, which is what
            // half-size colour is worst at; the bound is the one a
            // reference encoder reaches on these same pictures.
            let error = mean_error(&rgb, &decoded.rgb);
            assert!(error < 20.0, "{width} by {height}: {error}");
        }
    }

    #[test]
    fn the_finest_detail_a_picture_can_have_still_fits_the_tables() {
        // Black and white from one pixel to the next is the pattern that
        // puts the most into the last coefficient of a block: about 1020,
        // ten bits, which the standard's tables have a code for.
        let mut rgb = Vec::new();
        for y in 0..16 {
            for x in 0..16 {
                let level = if (x + y) % 2 == 0 { 0 } else { 255 };
                rgb.extend_from_slice(&[level, level, level]);
            }
        }
        let jpeg = encode_jpeg(16, 16, &rgb, 100).expect("a JPEG");
        let decoded = decode(&jpeg);
        assert_eq!((decoded.width, decoded.height), (16, 16));
        let error = mean_error(&rgb, &decoded.rgb);
        assert!(error < 8.0, "{error}");
    }

    #[test]
    fn a_higher_quality_keeps_more_of_the_picture() {
        let rgb = scene(64, 48);
        let low = encode_jpeg(64, 48, &rgb, 20).expect("a JPEG");
        let high = encode_jpeg(64, 48, &rgb, 95).expect("a JPEG");
        let low_error = mean_error(&rgb, &decode(&low).rgb);
        let high_error = mean_error(&rgb, &decode(&high).rgb);
        assert!(high_error < low_error, "{high_error} and {low_error}");
        assert!(high_error < 1.5, "{high_error}");
        assert!(low_error > 1.0, "{low_error}");
        // The smallest picture is a few hundred bytes, the largest a few
        // thousand: a screenshot is far bigger and stays far smaller than
        // its pixels.
        assert!(low.len() < high.len());
        // A quality outside the range is taken as the nearest one.
        assert_eq!(
            encode_jpeg(64, 48, &rgb, 0).expect("a JPEG"),
            encode_jpeg(64, 48, &rgb, 1).expect("a JPEG")
        );
        assert_eq!(
            encode_jpeg(64, 48, &rgb, 200).expect("a JPEG"),
            encode_jpeg(64, 48, &rgb, 100).expect("a JPEG")
        );
    }

    #[test]
    fn a_screenshot_is_much_smaller_than_its_pixels() {
        let (width, height) = screenshot_size(1920, 1080);
        let rgb = scene(width as usize, height as usize);
        let jpeg = encode_jpeg(width, height, &rgb, SCREENSHOT_QUALITY).expect("a JPEG");
        assert!(jpeg.len() * 10 < rgb.len(), "{} bytes", jpeg.len());
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]);
    }
}
