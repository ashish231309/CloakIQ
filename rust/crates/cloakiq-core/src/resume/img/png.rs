//! PNG: a screenshot or a camera roll. Baseline decoder for the non-interlaced
//! cases a resume actually arrives as — 8-bit gray, RGB, palette, gray+alpha
//! and RGBA — plus a plain encoder used to hand images around.

use super::super::docx_inflate;
use super::Rgb;

/// A `u32` big-endian read.
fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// The CRC-32 every PNG chunk carries, checked so truncated or flipped files
/// fail instead of decoding into noise.
fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let mut value = i as u32;
            for _ in 0..8 {
                value = if value & 1 != 0 {
                    0xEDB8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
            }
            *slot = value;
        }
        table
    });
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc = table[((crc ^ u32::from(*byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// Reverses one row's filter in place. `previous` is the prior row (zeros for
/// the first), `stride` the byte length of a pixel.
fn unfilter_row(filter: u8, row: &mut [u8], previous: &[u8], stride: usize) -> Result<(), ()> {
    match filter {
        0 => {}
        1 => {
            for i in stride..row.len() {
                row[i] = row[i].wrapping_add(row[i - stride]);
            }
        }
        2 => {
            for (i, pixel) in row.iter_mut().enumerate() {
                *pixel = pixel.wrapping_add(previous.get(i).copied().unwrap_or(0));
            }
        }
        3 => {
            for i in 0..row.len() {
                let left = if i >= stride { row[i - stride] } else { 0 };
                let up = previous.get(i).copied().unwrap_or(0);
                row[i] = row[i].wrapping_add(((u16::from(left) + u16::from(up)) / 2) as u8);
            }
        }
        4 => {
            for i in 0..row.len() {
                let left = if i >= stride { row[i - stride] } else { 0 };
                let up = previous.get(i).copied().unwrap_or(0);
                let up_left = if i >= stride {
                    previous.get(i - stride).copied().unwrap_or(0)
                } else {
                    0
                };
                let p = i32::from(left) + i32::from(up) - i32::from(up_left);
                let (pa, pb, pc) = (
                    p.abs_diff(i32::from(left)),
                    p.abs_diff(i32::from(up)),
                    p.abs_diff(i32::from(up_left)),
                );
                let predictor = if pa <= pb && pa <= pc {
                    left
                } else if pb <= pc {
                    up
                } else {
                    up_left
                };
                row[i] = row[i].wrapping_add(predictor);
            }
        }
        _ => return Err(()),
    }
    Ok(())
}

/// Expands one packed row (bit depths below 8) into one byte per sample.
fn unpack_samples(row: &[u8], depth: u8, channels: usize, width: usize) -> Option<Vec<u8>> {
    if depth == 8 {
        return Some(row.to_vec());
    }
    let mut out = Vec::with_capacity(width * channels);
    let per_byte = usize::from(8u8 / depth);
    let mask = (1u16 << depth) - 1;
    for (index, value) in row.iter().enumerate() {
        let sample_index = index * per_byte;
        for lane in 0..per_byte {
            let pixel = sample_index + lane;
            if pixel >= width * channels {
                break;
            }
            let shift = 8 - depth * (lane as u8 + 1);
            out.push(((*value as u16 >> shift) & mask) as u8);
        }
    }
    if out.len() == width * channels {
        Some(out)
    } else {
        None
    }
}

/// Decodes a PNG into pixels. Interlaced and 16-bit files are rejected —
/// a resume's screenshots do not use either.
pub(crate) fn decode(bytes: &[u8]) -> Result<Rgb, ()> {
    if bytes.len() < 8 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(());
    }
    let mut width = 0usize;
    let mut height = 0usize;
    let mut depth = 0u8;
    let mut colour = 0u8;
    let mut interlace = 0u8;
    let mut palette: Option<Vec<[u8; 3]>> = None;
    let mut alpha_palette: Option<Vec<u8>> = None;
    let mut idat: Vec<u8> = Vec::new();
    let mut seen_ihdr = false;
    let mut seen_iend = false;

    let mut pos = 8;
    while pos + 8 <= bytes.len() {
        let length = be32(&bytes[pos..]) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(length)
            .filter(|end| *end + 4 <= bytes.len())
            .ok_or(())?;
        let stored = be32(&bytes[data_end..]);
        if crc32(&bytes[pos + 4..data_end]) != stored {
            return Err(());
        }
        let data = &bytes[data_start..data_end];
        match kind {
            b"IHDR" => {
                if length != 13 || seen_ihdr {
                    return Err(());
                }
                seen_ihdr = true;
                width = be32(data) as usize;
                height = be32(&data[4..]) as usize;
                depth = data[8];
                colour = data[9];
                interlace = data[12];
                if width == 0 || height == 0 || width > 20_000 || height > 20_000 {
                    return Err(());
                }
            }
            b"PLTE" => {
                if !length.is_multiple_of(3) || length > 256 * 3 {
                    return Err(());
                }
                palette = Some(
                    data.as_chunks::<3>()
                        .0
                        .iter()
                        .map(|entry| [entry[0], entry[1], entry[2]])
                        .collect(),
                );
            }
            b"tRNS" => {
                if colour == 3 {
                    alpha_palette = Some(data.to_vec());
                }
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => {
                seen_iend = true;
                break;
            }
            _ => {}
        }
        pos = data_end + 4;
    }
    if !seen_ihdr || !seen_iend || idat.is_empty() || interlace != 0 {
        return Err(());
    }

    let channels: usize = match colour {
        0 => 1, // gray
        2 => 3, // rgb
        3 => 1, // palette index
        4 => 2, // gray + alpha
        6 => 4, // rgba
        _ => return Err(()),
    };
    if !matches!(depth, 1 | 2 | 4 | 8) && depth != 16 {
        return Err(());
    }
    if depth == 16 {
        return Err(()); // 16-bit: rare for screens, rejected with the rest
    }
    if colour == 3 && palette.is_none() {
        return Err(());
    }

    // The IDAT is a zlib stream; the shared inflater reads raw deflate, so
    // the two-byte header and the trailing Adler-32 come off first.
    if idat.len() < 6 || (idat[0] & 0x0F) != 8 {
        return Err(());
    }
    let header = (u16::from(idat[0]) << 8) | u16::from(idat[1]);
    if header % 31 != 0 {
        return Err(());
    }
    let raw = docx_inflate::inflate(&idat[2..idat.len() - 4])?;
    let bits_per_pixel = channels * usize::from(depth);
    let stride = (width * bits_per_pixel).div_ceil(8);
    let row_bytes = 1 + stride; // filter byte + row
    if raw.len() != row_bytes * height {
        return Err(());
    }

    let mut image = Rgb::new(width as u32, height as u32);
    let mut previous = vec![0u8; stride];
    for y in 0..height {
        let start = y * row_bytes;
        let filter = raw[start];
        let mut row = raw[start + 1..start + row_bytes].to_vec();
        unfilter_row(
            filter,
            &mut row,
            &previous,
            (channels * usize::from(depth)).div_ceil(8),
        )?;
        let samples = unpack_samples(&row, depth, channels, width).ok_or(())?;
        for x in 0..width {
            let at = x * channels;
            let pixel: [u8; 3] = match colour {
                0 => {
                    let g = samples[at];
                    [g, g, g]
                }
                2 => [samples[at], samples[at + 1], samples[at + 2]],
                3 => {
                    let index = usize::from(samples[at]);
                    *palette.as_ref().ok_or(())?.get(index).ok_or(())?
                }
                4 => {
                    let g = samples[at];
                    [g, g, g]
                }
                6 => [samples[at], samples[at + 1], samples[at + 2]],
                _ => return Err(()),
            };
            let (mut r, mut g, mut b) = (pixel[0], pixel[1], pixel[2]);
            let alpha = match colour {
                4 => samples[at + 1],
                6 => samples[at + 3],
                3 => alpha_palette
                    .as_ref()
                    .and_then(|table| table.get(usize::from(samples[at])))
                    .copied()
                    .unwrap_or(255),
                _ => 255,
            };
            if alpha != 255 {
                // Composite over white, the way a viewer would.
                let blend = |channel: u8| -> u8 {
                    let value =
                        u16::from(channel) * u16::from(alpha) + 255 * (255 - u16::from(alpha));
                    ((value + 127) / 255) as u8
                };
                r = blend(r);
                g = blend(g);
                b = blend(b);
            }
            image.set_pixel(x as u32, y as u32, [r, g, b]);
        }
        previous = row;
    }
    Ok(image)
}

/// Encodes pixels as an 8-bit RGB PNG: signature, IHDR, one IDAT, IEND.
/// Test-side only: what leaves this pipeline is always JPEG.
#[cfg(test)]
pub(crate) fn encode(image: &Rgb) -> Vec<u8> {
    let mut raw = Vec::with_capacity(image.rgb.len() + image.height as usize);
    for y in 0..image.height {
        raw.push(0); // filter: none — encoder-side simplicity beats bytes here
        let start = (y * image.width) as usize * 3;
        raw.extend_from_slice(&image.rgb[start..start + image.width as usize * 3]);
    }
    let compressed = deflate(&raw);

    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let push_chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_input = kind.to_vec();
        crc_input.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    };
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&image.width.to_be_bytes());
    ihdr.extend_from_slice(&image.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // depth 8, colour RGB, no interlace
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(&mut out, b"IDAT", &compressed);
    push_chunk(&mut out, b"IEND", &[]);
    out
}

/// A stored-block DEFLATE stream: every byte literal, max 65535 per block.
/// Files this produces are larger than zlib's, and always valid.
#[cfg(test)]
fn deflate(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 65_000 * 5 + 16);
    out.extend_from_slice(&[0x78, 0x01]); // zlib header: deflate, no preset dict
    let mut offset = 0;
    loop {
        let take = (raw.len() - offset).min(65_535);
        let final_block = offset + take == raw.len();
        out.push(u8::from(final_block)); // BFINAL, BTYPE=00 stored
        out.extend_from_slice(&(take as u16).to_le_bytes());
        out.extend_from_slice(&(!(take as u16)).to_le_bytes());
        out.extend_from_slice(&raw[offset..offset + take]);
        offset += take;
        if final_block {
            break;
        }
    }
    // Adler-32, the checksum zlib trailers carry.
    let (mut a, mut b) = (1u32, 0u32);
    for byte in raw {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(width: u32, height: u32) -> Rgb {
        let mut image = Rgb::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let value = if (x / 5 + y / 5) % 2 == 0 { 40 } else { 215 };
                image.set_pixel(x, y, [value, value.saturating_add(20), 128]);
            }
        }
        image
    }

    #[test]
    fn roundtrip_keeps_pixels() {
        let image = checker(37, 19);
        let bytes = encode(&image);
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let decoded = decode(&bytes).unwrap();
        assert_eq!((decoded.width, decoded.height), (37, 19));
        assert_eq!(decoded.rgb, image.rgb);
    }

    #[test]
    fn truncated_and_flipped_files_fail() {
        let bytes = encode(&checker(8, 8));
        assert!(decode(&bytes[..bytes.len() - 12]).is_err());
        let mut flipped = bytes.clone();
        let at = flipped.len() - 20;
        flipped[at] ^= 0xFF;
        assert!(decode(&flipped).is_err());
        assert!(decode(b"not a png").is_err());
    }
}
