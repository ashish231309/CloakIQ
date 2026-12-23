//! Baseline JPEG: the decode of a photo or a scanned page and the encode
//! of a page handed to the AI step. Sequential 8-bit DCT Huffman — the
//! subset every camera and scanner writes.

use super::Rgb;

/// Zigzag: the order DCT coefficients are written in.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// `COS[u][x] = cos((2x + 1) u π / 16)` for the separable DCT passes.
fn cos_table() -> &'static [[f64; 8]; 8] {
    static TABLE: std::sync::OnceLock<[[f64; 8]; 8]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [[0.0; 8]; 8];
        for (u, row) in table.iter_mut().enumerate() {
            for (x, cell) in row.iter_mut().enumerate() {
                *cell = (((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI) / 16.0).cos();
            }
        }
        table
    })
}

/// `C(u) = 1/√2` at 0, else 1.
fn scale(u: usize) -> f64 {
    if u == 0 {
        std::f64::consts::FRAC_1_SQRT_2
    } else {
        1.0
    }
}

/// The luminance quantization table of the JPEG spec, quality 50.
const STD_LUMA_QT: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// The chrominance quantization table of the JPEG spec, quality 50.
const STD_CHROMA_QT: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// A Huffman table in canonical order, with the ≤8-bit fast path.
#[derive(Clone)]
struct Huffman {
    /// The first and last code of each length (1..=16); `-1` when unused.
    min_code: [i32; 17],
    max_code: [i32; 17],
    /// Where the symbols of each length begin in `symbol`.
    base: [usize; 17],
    symbol: Vec<u8>,
    /// `fast[first eight bits] = symbol | (length << 8)`; `0` when empty.
    fast: [u16; 256],
}

impl Default for Huffman {
    fn default() -> Huffman {
        Huffman {
            min_code: [0; 17],
            max_code: [-1; 17],
            base: [0; 17],
            symbol: Vec::new(),
            fast: [0; 256],
        }
    }
}

impl Huffman {
    fn build(lengths: &[u8], symbols: &[u8]) -> Huffman {
        let mut table = Huffman {
            min_code: [0; 17],
            max_code: [-1; 17],
            base: [0; 17],
            symbol: symbols.to_vec(),
            fast: [0; 256],
        };
        let mut code = 0i32;
        let mut offset = 0usize;
        for len in 1..=16usize {
            let count = lengths[len - 1] as usize;
            table.base[len] = offset;
            if count > 0 {
                table.min_code[len] = code;
                table.max_code[len] = code + count as i32 - 1;
                code += count as i32;
                offset += count;
            }
            code <<= 1;
        }
        for len in 1..=8usize {
            let count = lengths[len - 1] as usize;
            for i in 0..count {
                let value = table.min_code[len] + i as i32;
                let slot = (value as usize) << (8 - len);
                let entry = u16::from(table.symbol[table.base[len] + i]) | ((len as u16) << 8);
                for fill in 0..(1usize << (8 - len)) {
                    table.fast[slot + fill] = entry;
                }
            }
        }
        table
    }

    fn decode(&self, bits: &mut BitReader) -> Result<u8, ()> {
        let peek = bits.peek(8) as usize;
        let fast = self.fast[peek];
        if fast != 0 {
            bits.consume((fast >> 8) as usize);
            return Ok((fast & 0xff) as u8);
        }
        // Codes longer than eight bits: walk them out bit by bit.
        let mut code = 0i32;
        for len in 1..=16 {
            code = (code << 1) | bits.next_bit() as i32;
            if self.max_code[len] >= 0 && code >= self.min_code[len] && code <= self.max_code[len] {
                let index = self.base[len] + (code - self.min_code[len]) as usize;
                return self.symbol.get(index).copied().ok_or(());
            }
        }
        Err(())
    }
}

/// The entropy-coded bytes with `0xFF 0x00` stuffing removed and every
/// marker (including the restart markers, which are counted instead)
/// stripped out.
fn collect_entropy(bytes: &[u8], mut pos: usize) -> Result<(Vec<u8>, usize), ()> {
    let mut out = Vec::new();
    while pos < bytes.len() {
        if bytes[pos] != 0xff {
            out.push(bytes[pos]);
            pos += 1;
            continue;
        }
        let marker = *bytes.get(pos + 1).ok_or(())?;
        match marker {
            0x00 => {
                out.push(0xff);
                pos += 2;
            }
            0xff => pos += 1,        // fill bytes before the real marker
            0xd0..=0xd7 => pos += 2, // restart: counted by the decoder
            _ => break,              // end of scan
        }
    }
    Ok((out, pos))
}

/// MSB-first bits over the destuffed entropy bytes; past the end reads as
/// zero, the padding the spec allows.
struct BitReader {
    bytes: Vec<u8>,
    pos: usize,
    buffer: u32,
    bits: u32,
    /// Total bits consumed — restart markers byte-align against this.
    consumed: u64,
}

impl BitReader {
    fn new(bytes: Vec<u8>) -> BitReader {
        BitReader {
            bytes,
            pos: 0,
            buffer: 0,
            bits: 0,
            consumed: 0,
        }
    }

    fn fill(&mut self) {
        while self.bits <= 24 {
            let byte = self.bytes.get(self.pos).copied().unwrap_or(0);
            self.pos += 1;
            self.buffer |= u32::from(byte) << (24 - self.bits);
            self.bits += 8;
        }
    }

    fn next_bit(&mut self) -> u32 {
        if self.bits == 0 {
            self.fill();
        }
        let bit = (self.buffer >> 31) & 1;
        self.buffer <<= 1;
        self.bits -= 1;
        self.consumed += 1;
        bit
    }

    fn peek(&mut self, count: usize) -> u32 {
        while self.bits < count as u32 {
            self.fill();
        }
        self.buffer >> (32 - count as u32)
    }

    fn consume(&mut self, count: usize) {
        while self.bits < count as u32 {
            self.fill();
        }
        self.buffer <<= count;
        self.bits -= count as u32;
        self.consumed += count as u64;
    }

    /// Byte-aligns for a restart marker.
    fn align(&mut self) {
        let rem = (8 - (self.consumed % 8)) % 8;
        if rem > 0 {
            self.consume(rem as usize);
        }
    }

    /// The spec's `receive`: `size` bits read big-endian.
    fn receive(&mut self, size: u32) -> i32 {
        if size == 0 {
            return 0;
        }
        let value = self.peek(size as usize) as i32;
        self.consume(size as usize);
        if value < (1 << (size - 1)) {
            // Below the midpoint: a negative difference, sign-extended.
            value - (1 << size) + 1
        } else {
            value
        }
    }
}

/// One frame component's decoded blocks.
struct Block {
    horizontal: usize,
    vertical: usize,
    samples: Vec<u8>,
    sample_width: usize,
    sample_height: usize,
    dc: i32,
}

/// Decodes a baseline JPEG into pixels.
pub(crate) fn decode(bytes: &[u8]) -> Result<Rgb, ()> {
    if bytes.len() < 2 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return Err(());
    }
    let mut pos = 2usize;
    let mut quant: Vec<[u16; 64]> = vec![[0; 64]; 4];
    let mut huffman_dc: Vec<Huffman> = vec![Huffman::default(); 4];
    let mut huffman_ac: Vec<Huffman> = vec![Huffman::default(); 4];
    let mut width = 0usize;
    let mut height = 0usize;
    // (id, sampling, quantizer) per frame component.
    let mut specs: Vec<(u8, u8, u8)> = Vec::new();
    // (dc table, ac table) per frame component, filled at the scan.
    let mut scan_tables: Vec<(u8, u8)> = Vec::new();
    let mut restart_interval = 0usize;

    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xff {
            pos += 1;
            continue;
        }
        let marker = bytes[pos + 1];
        pos += 2;
        match marker {
            0xd8 | 0x01 | 0xd0..=0xd7 => {}
            0xd9 => break,
            0xc0 | 0xc1 => {
                // SOF0 / SOF1: sequential DCT, the frame this decoder reads.
                // The segment's own two-byte length leads the payload.
                let base = pos + 2;
                if base + 6 > bytes.len() || bytes[base] != 8 {
                    return Err(());
                }
                height = u16::from_be_bytes([bytes[base + 1], bytes[base + 2]]) as usize;
                width = u16::from_be_bytes([bytes[base + 3], bytes[base + 4]]) as usize;
                let count = bytes[base + 5] as usize;
                if count == 0 || count > 4 || width == 0 || height == 0 {
                    return Err(());
                }
                specs.clear();
                let mut at = base + 6;
                for _ in 0..count {
                    if at + 3 > bytes.len() {
                        return Err(());
                    }
                    specs.push((bytes[at], bytes[at + 1], bytes[at + 2]));
                    at += 3;
                }
                scan_tables = vec![(0, 0); count];
                pos = at;
            }
            0xc2 => {
                return Err(());
            }
            0xc4 => {
                // DHT: its own two-byte length leads the payload.
                let end = pos + segment_length(bytes, pos)?;
                let mut at = pos + 2;
                while at < end {
                    let info = bytes[at];
                    at += 1;
                    let table = usize::from(info & 0x0f);
                    if table > 3 || at + 16 > end {
                        return Err(());
                    }
                    let mut lengths = [0u8; 16];
                    lengths.copy_from_slice(&bytes[at..at + 16]);
                    at += 16;
                    let count: usize = lengths.iter().map(|&l| l as usize).sum();
                    if at + count > end {
                        return Err(());
                    }
                    let built = Huffman::build(&lengths, &bytes[at..at + count]);
                    at += count;
                    if info & 0xf0 == 0 {
                        huffman_dc[table] = built;
                    } else {
                        huffman_ac[table] = built;
                    }
                }
                pos = end;
            }
            0xdb => {
                // DQT: precision/table byte, then 64 values in zigzag order.
                let end = pos + segment_length(bytes, pos)?;
                let mut at = pos + 2;
                while at < end {
                    let info = bytes[at];
                    at += 1;
                    let table = usize::from(info & 0x0f);
                    if table > 3 {
                        return Err(());
                    }
                    let sixteen = info & 0x10 != 0;
                    for slot in 0..64 {
                        let value = if sixteen {
                            if at + 2 > end {
                                return Err(());
                            }
                            let v = u16::from_be_bytes([bytes[at], bytes[at + 1]]);
                            at += 2;
                            v
                        } else {
                            if at >= end {
                                return Err(());
                            }
                            let v = u16::from(bytes[at]);
                            at += 1;
                            v
                        };
                        quant[table][ZIGZAG[slot]] = value;
                    }
                }
                pos = end;
            }
            0xdd => {
                // DRI: the two-byte interval after the length.
                let end = pos + segment_length(bytes, pos)?;
                if pos + 4 > end {
                    return Err(());
                }
                restart_interval = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
                pos = end;
            }
            0xee => {
                // APP14: Adobe's marker and its transform byte decide
                // nothing here — four-component scans read as inverted CMYK.
                let end = pos + segment_length(bytes, pos)?;
                pos = end;
            }
            0xda => {
                // The scan: component table assignments, then entropy.
                let header_end = pos + segment_length(bytes, pos)?;
                let count = bytes[pos + 2] as usize;
                if count == 0 || count > 4 || pos + 3 + 2 * count + 3 > header_end {
                    return Err(());
                }
                let mut at = pos + 3;
                let mut order: Vec<usize> = Vec::new();
                for _ in 0..count {
                    let id = bytes[at];
                    let tables = bytes[at + 1];
                    at += 2;
                    let index = specs
                        .iter()
                        .position(|(spec_id, _, _)| *spec_id == id)
                        .ok_or(())?;
                    scan_tables[index] = (tables >> 4, tables & 0x0f);
                    order.push(index);
                }
                pos = header_end;
                let (entropy, _) = collect_entropy(bytes, pos)?;
                let rgb = decode_scan(
                    &entropy,
                    &specs,
                    &scan_tables,
                    &order,
                    &quant,
                    &huffman_dc,
                    &huffman_ac,
                    width,
                    height,
                    restart_interval,
                )?;
                return Ok(rgb);
            }
            _ => {
                pos += segment_length(bytes, pos)?;
            }
        }
    }
    Err(())
}

/// The two-byte segment length, counting itself.
fn segment_length(bytes: &[u8], at: usize) -> Result<usize, ()> {
    let value = u16::from_be_bytes([*bytes.get(at).ok_or(())?, *bytes.get(at + 1).ok_or(())?]);
    Ok(usize::from(value))
}

#[allow(clippy::too_many_arguments)]
fn decode_scan(
    entropy: &[u8],
    specs: &[(u8, u8, u8)],
    scan_tables: &[(u8, u8)],
    order: &[usize],
    quant: &[[u16; 64]],
    huffman_dc: &[Huffman],
    huffman_ac: &[Huffman],
    width: usize,
    height: usize,
    restart_interval: usize,
) -> Result<Rgb, ()> {
    let max_h = order
        .iter()
        .map(|&i| usize::from(specs[i].1 >> 4))
        .max()
        .unwrap_or(1);
    let max_v = order
        .iter()
        .map(|&i| usize::from(specs[i].1 & 0x0f))
        .max()
        .unwrap_or(1);
    let mcus_x = width.div_ceil(8 * max_h);
    let mcus_y = height.div_ceil(8 * max_v);

    let mut blocks: Vec<Block> = specs
        .iter()
        .map(|(_, hv, _)| {
            let h = usize::from(hv >> 4);
            let v = usize::from(hv & 0x0f);
            Block {
                horizontal: h.max(1),
                vertical: v.max(1),
                samples: vec![0; mcus_x * h.max(1) * 8 * mcus_y * v.max(1) * 8],
                sample_width: mcus_x * h.max(1) * 8,
                sample_height: mcus_y * v.max(1) * 8,
                dc: 0,
            }
        })
        .collect();

    let mut bits = BitReader::new(entropy.to_vec());
    let mut mcu_index = 0usize;
    for my in 0..mcus_y {
        for mx in 0..mcus_x {
            if restart_interval > 0 && mcu_index > 0 && mcu_index.is_multiple_of(restart_interval) {
                bits.align();
                for &index in order {
                    blocks[index].dc = 0;
                }
            }
            for &index in order {
                let (dc_table, ac_table) = scan_tables[index];
                let quant_index = usize::from(specs[index].2);
                let qt = *quant.get(quant_index).ok_or(())?;
                let block = &mut blocks[index];
                let horizontal = block.horizontal;
                let vertical = block.vertical;
                for by in 0..vertical {
                    for bx in 0..horizontal {
                        let mut coefficients = [0i32; 64];
                        // DC.
                        let symbol = huffman_dc
                            .get(usize::from(dc_table))
                            .ok_or(())?
                            .decode(&mut bits)?;
                        let size = u32::from(symbol);
                        if size > 11 {
                            return Err(());
                        }
                        block.dc += bits.receive(size);
                        coefficients[0] = block.dc * i32::from(qt[0]);
                        // AC.
                        let mut k = 1usize;
                        while k < 64 {
                            let rs = huffman_ac
                                .get(usize::from(ac_table))
                                .ok_or(())?
                                .decode(&mut bits)?;
                            let run = usize::from(rs >> 4);
                            let size = u32::from(rs & 0x0f);
                            if size == 0 {
                                if run == 15 {
                                    k += 16;
                                    continue;
                                }
                                break; // end of block
                            }
                            k += run;
                            if k >= 64 {
                                return Err(());
                            }
                            // `k` walks the zigzag; the block and the
                            // quantizer are in natural order.
                            let natural = ZIGZAG[k];
                            coefficients[natural] = bits.receive(size) * i32::from(qt[natural]);
                            k += 1;
                        }
                        let origin_x = (mx * horizontal + bx) * 8;
                        let origin_y = (my * vertical + by) * 8;
                        idct_into(&coefficients, block, origin_x, origin_y);
                    }
                }
            }
            mcu_index += 1;
        }
    }

    // Upsample each component to full size and paint the pixels.
    let ncomp = specs.len();
    let mut rgb = Rgb::new(width as u32, height as u32);
    for y in 0..height {
        for x in 0..width {
            let mut value = [0i32; 4];
            for (ci, plane) in blocks.iter().enumerate().take(ncomp) {
                let sx = (x * plane.horizontal / max_h).min(plane.sample_width - 1);
                let sy = (y * plane.vertical / max_v).min(plane.sample_height - 1);
                value[ci] = i32::from(plane.samples[sy * plane.sample_width + sx]);
            }
            let pixel = match ncomp {
                1 => [value[0] as u8, value[0] as u8, value[0] as u8],
                3 => ycbcr_to_rgb(value[0], value[1], value[2]),
                4 => {
                    // Adobe's inverted CMYK.
                    let k = value[3];
                    let scale = |c: i32| ((255 - c) * (255 - k) / 255) as u8;
                    [scale(value[0]), scale(value[1]), scale(value[2])]
                }
                _ => return Err(()),
            };
            rgb.set_pixel(x as u32, y as u32, pixel);
        }
    }
    Ok(rgb)
}

fn ycbcr_to_rgb(y: i32, cb: i32, cr: i32) -> [u8; 3] {
    let cb = cb - 128;
    let cr = cr - 128;
    let r = y as f64 + 1.402 * cr as f64;
    let g = y as f64 - 0.344_136 * cb as f64 - 0.714_136 * cr as f64;
    let b = y as f64 + 1.772 * cb as f64;
    [
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
    ]
}

/// The separable 8×8 inverse DCT into the plane's samples (clamped).
#[allow(clippy::needless_range_loop)] // fixed 8×8 kernel: index arithmetic is the point
fn idct_into(coefficients: &[i32; 64], block: &mut Block, origin_x: usize, origin_y: usize) {
    // Rows: each coefficient row to eight spatial samples.
    let mut rows = [[0f64; 8]; 8];
    for v in 0..8 {
        for x in 0..8 {
            let mut sum = 0.0f64;
            for u in 0..8 {
                let coefficient = coefficients[v * 8 + u];
                if coefficient != 0 {
                    sum += scale(u) * coefficient as f64 * cos_table()[u][x];
                }
            }
            rows[v][x] = sum;
        }
    }
    // Columns, then the 1/4 normalization.
    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0.0f64;
            for v in 0..8 {
                let value = rows[v][x];
                if value != 0.0 {
                    sum += scale(v) * value * cos_table()[v][y];
                }
            }
            let sample = (sum / 4.0 + 128.0).round().clamp(0.0, 255.0) as u8;
            let at = (origin_y + y) * block.sample_width + origin_x + x;
            if let Some(slot) = block.samples.get_mut(at) {
                *slot = sample;
            }
        }
    }
}

// ───────────────────────────── encode ─────────────────────────────

/// The standard Huffman tables of the JPEG spec (K.3).
const STD_DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const STD_DC_LUMA_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const STD_AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const STD_AC_LUMA_VALUES: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];
const STD_DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const STD_DC_CHROMA_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const STD_AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const STD_AC_CHROMA_VALUES: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

/// Canonical codes for a spec table: `symbol → (code, length)`.
fn codes_for(bits: &[u8; 16], values: &[u8]) -> std::collections::HashMap<u8, (u16, u8)> {
    let mut map = std::collections::HashMap::new();
    let mut code = 0u16;
    let mut k = 0usize;
    for (index, &count) in bits.iter().enumerate() {
        let len = (index + 1) as u8;
        for _ in 0..count {
            if k < values.len() {
                map.insert(values[k], (code, len));
            }
            code = code.wrapping_add(1);
            k += 1;
        }
        code <<= 1;
    }
    map
}

/// Encodes pixels as a baseline JPEG at `quality` (1..=100), 4:4:4 so no
/// chroma is averaged away.
pub(crate) fn encode(image: &Rgb, quality: u8) -> Result<Vec<u8>, ()> {
    let quality = quality.clamp(1, 100);
    let scale_factor = if quality < 50 {
        5000 / i32::from(quality)
    } else {
        200 - 2 * i32::from(quality)
    };
    let scale_qt = |table: &[u16; 64]| -> [u16; 64] {
        let mut out = [0u16; 64];
        for (slot, &value) in table.iter().enumerate() {
            let scaled = (i32::from(value) * scale_factor + 50) / 100;
            out[slot] = scaled.clamp(1, 255) as u16;
        }
        out
    };
    let luma_qt = scale_qt(&STD_LUMA_QT);
    let chroma_qt = scale_qt(&STD_CHROMA_QT);

    let width = image.width as usize;
    let height = image.height as usize;
    let blocks_x = width.div_ceil(8);
    let blocks_y = height.div_ceil(8);
    let stride = blocks_x * 8;

    // YCbCr planes, padded to the block grid by edge replication.
    let mut planes: Vec<Vec<i32>> = vec![vec![0; stride * blocks_y * 8]; 3];
    for y in 0..height {
        for x in 0..width {
            let [r, g, b] = image.pixel(x as u32, y as u32);
            let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
            let y_value = (0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64).round() as i32;
            let cb = ((b - y_value) as f64 * 0.564 + 128.0).round() as i32;
            let cr = ((r - y_value) as f64 * 0.713 + 128.0).round() as i32;
            let at = y * stride + x;
            planes[0][at] = y_value.clamp(0, 255);
            planes[1][at] = cb.clamp(0, 255);
            planes[2][at] = cr.clamp(0, 255);
        }
    }
    // Pad the right and bottom edges into the partial blocks.
    for plane in &mut planes {
        for y in 0..height {
            let fill = plane[y * stride + width - 1];
            for x in width..stride {
                plane[y * stride + x] = fill;
            }
        }
        let last = plane[(height - 1) * stride..height * stride].to_vec();
        for y in height..blocks_y * 8 {
            plane[y * stride..(y + 1) * stride].copy_from_slice(&last);
        }
    }

    let dc_luma = codes_for(&STD_DC_LUMA_BITS, &STD_DC_LUMA_VALUES);
    let ac_luma = codes_for(&STD_AC_LUMA_BITS, &STD_AC_LUMA_VALUES);
    let dc_chroma = codes_for(&STD_DC_CHROMA_BITS, &STD_DC_CHROMA_VALUES);
    let ac_chroma = codes_for(&STD_AC_CHROMA_BITS, &STD_AC_CHROMA_VALUES);

    let mut out: Vec<u8> = vec![0xff, 0xd8];
    // DQT: table 0 luma, table 1 chroma, in zigzag order.
    for (id, table) in [(0u8, &luma_qt), (1u8, &chroma_qt)] {
        out.extend_from_slice(&[0xff, 0xdb, 0x00, 0x43, id]);
        for slot in ZIGZAG {
            out.push(table[slot] as u8);
        }
    }
    // SOF0: precision, size, three components.
    out.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08]);
    out.extend_from_slice(&(height as u16).to_be_bytes());
    out.extend_from_slice(&(width as u16).to_be_bytes());
    out.push(3);
    out.extend_from_slice(&[1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);
    // DHT: the four spec tables.
    for (class_id, bits, values) in [
        (0u8, &STD_DC_LUMA_BITS, &STD_DC_LUMA_VALUES[..]),
        (0x10u8, &STD_AC_LUMA_BITS, &STD_AC_LUMA_VALUES[..]),
        (1u8, &STD_DC_CHROMA_BITS, &STD_DC_CHROMA_VALUES[..]),
        (0x11u8, &STD_AC_CHROMA_BITS, &STD_AC_CHROMA_VALUES[..]),
    ] {
        let length = 2 + 1 + 16 + values.len();
        out.extend_from_slice(&[0xff, 0xc4]);
        out.extend_from_slice(&(length as u16).to_be_bytes());
        out.push(class_id);
        out.extend_from_slice(bits);
        out.extend_from_slice(values);
    }
    // SOS: three components, tables 0/0 for luma and 1/1 for chroma.
    out.extend_from_slice(&[
        0xff, 0xda, 0x00, 0x0c, 3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0,
    ]);

    let mut writer = EntropyWriter::new();
    let mut previous_dc = [0i32; 3];
    for block_y in 0..blocks_y {
        for block_x in 0..blocks_x {
            for component in 0..3 {
                let qt = if component == 0 { &luma_qt } else { &chroma_qt };
                let dc_table = if component == 0 { &dc_luma } else { &dc_chroma };
                let ac_table = if component == 0 { &ac_luma } else { &ac_chroma };
                let mut samples = [0f64; 64];
                for v in 0..8 {
                    for u in 0..8 {
                        samples[v * 8 + u] =
                            planes[component][(block_y * 8 + v) * stride + block_x * 8 + u] as f64
                                - 128.0;
                    }
                }
                let coefficients = forward_dct(&samples, qt);
                encode_block(
                    &mut writer,
                    &coefficients,
                    &mut previous_dc[component],
                    dc_table,
                    ac_table,
                );
            }
        }
    }
    writer.finish(&mut out);
    out.extend_from_slice(&[0xff, 0xd9]);
    Ok(out)
}

/// The separable forward DCT, quantized in natural order.
#[allow(clippy::needless_range_loop)] // fixed 8×8 kernel: index arithmetic is the point
fn forward_dct(samples: &[f64; 64], qt: &[u16; 64]) -> [i32; 64] {
    let mut rows = [[0f64; 8]; 8];
    for v in 0..8 {
        for u in 0..8 {
            let mut sum = 0.0f64;
            for x in 0..8 {
                sum += samples[v * 8 + x] * cos_table()[u][x];
            }
            rows[v][u] = sum * scale(u);
        }
    }
    let mut coefficients = [0i32; 64];
    for u in 0..8 {
        for v in 0..8 {
            let mut sum = 0.0f64;
            for y in 0..8 {
                sum += rows[y][u] * cos_table()[v][y];
            }
            let value = (sum * scale(v) / 4.0 / f64::from(qt[v * 8 + u])).round() as i32;
            coefficients[v * 8 + u] = value.clamp(-1023, 1023);
        }
    }
    coefficients
}

/// The entropy writer: Huffman codes with `0xFF` bytes stuffed.
struct EntropyWriter {
    bytes: Vec<u8>,
    buffer: u32,
    bits: u32,
}

impl EntropyWriter {
    fn new() -> EntropyWriter {
        EntropyWriter {
            bytes: Vec::new(),
            buffer: 0,
            bits: 0,
        }
    }

    fn put(&mut self, code: u16, length: u8) {
        let mask = (1u32 << length) - 1;
        self.buffer = (self.buffer << length) | (u32::from(code) & mask);
        self.bits += u32::from(length);
        while self.bits >= 8 {
            self.bits -= 8;
            let byte = ((self.buffer >> self.bits) & 0xff) as u8;
            self.bytes.push(byte);
            if byte == 0xff {
                self.bytes.push(0x00); // stuff
            }
        }
    }

    fn finish(mut self, out: &mut Vec<u8>) {
        if self.bits > 0 {
            let pad = 8 - self.bits;
            self.put((1u16 << pad) - 1, pad as u8); // pad with 1s
        }
        out.extend_from_slice(&self.bytes);
    }
}

/// The category of a coefficient: how many bits its magnitude needs.
fn magnitude(value: i32) -> u32 {
    if value == 0 {
        0
    } else {
        (value.unsigned_abs() as u64).ilog2() + 1
    }
}

fn encode_block(
    writer: &mut EntropyWriter,
    coefficients: &[i32; 64],
    previous_dc: &mut i32,
    dc_table: &std::collections::HashMap<u8, (u16, u8)>,
    ac_table: &std::collections::HashMap<u8, (u16, u8)>,
) {
    // DC: the difference from the previous block, in natural order.
    let dc = coefficients[0];
    let diff = dc - *previous_dc;
    *previous_dc = dc;
    let size = magnitude(diff);
    if let Some(&(code, length)) = dc_table.get(&(size as u8)) {
        writer.put(code, length);
    }
    if size > 0 {
        let bits = if diff < 0 {
            // Ones' complement of the magnitude, `size` bits wide.
            (((1i32 << size) - 1) + diff) as u16
        } else {
            diff as u16
        };
        writer.put(bits, size as u8);
    }
    // AC: run/size pairs in zigzag order, then EOB.
    let mut end = 64;
    while end > 1 && coefficients[ZIGZAG[end - 1]] == 0 {
        end -= 1;
    }
    let mut run = 0usize;
    for zigzag_index in 1..end {
        let value = coefficients[ZIGZAG[zigzag_index]];
        if value == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            if let Some(&(code, length)) = ac_table.get(&0xf0) {
                writer.put(code, length);
            }
            run -= 16;
        }
        let size = magnitude(value);
        let symbol = ((run as u8) << 4) | size as u8;
        if let Some(&(code, length)) = ac_table.get(&symbol) {
            writer.put(code, length);
        }
        let bits = if value < 0 {
            (((1i32 << size) - 1) + value) as u16
        } else {
            value as u16
        };
        writer.put(bits, size as u8);
        run = 0;
    }
    if end < 64 {
        if let Some(&(code, length)) = ac_table.get(&0x00) {
            writer.put(code, length); // EOB
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(width: u32, height: u32) -> Rgb {
        let mut image = Rgb::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let r = (x * 255 / width.max(1)) as u8;
                let g = (y * 255 / height.max(1)) as u8;
                let b = if (x / 4 + y / 4) % 2 == 0 { 230 } else { 25 };
                image.set_pixel(x, y, [r, g, b]);
            }
        }
        image
    }

    #[test]
    fn roundtrip_keeps_size_and_color() {
        let image = gradient(40, 24);
        let bytes = encode(&image, 80).unwrap();
        assert_eq!(&bytes[..2], &[0xff, 0xd8]);
        let decoded = decode(&bytes).unwrap();
        assert_eq!((decoded.width, decoded.height), (40, 24));
        for (x, y) in [(0, 0), (39, 23), (20, 12), (5, 17), (31, 3)] {
            let want = image.pixel(x, y);
            let got = decoded.pixel(x, y);
            for c in 0..3 {
                assert!(
                    i32::from(want[c]).abs_diff(i32::from(got[c])) <= 24,
                    "pixel ({x},{y}) channel {c}: {:?} vs {:?}",
                    want,
                    got
                );
            }
        }
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(decode(b"not a jpeg at all").is_err());
        assert!(decode(&[0xff, 0xd8, 0xff, 0xd9]).is_err());
    }
}
