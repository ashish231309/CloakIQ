//! DEFLATE as RFC 1951 defines it, enough to read the entries of a .docx.
//!
//! The Electron app decompresses with JSZip, which reads the same streams;
//! this is the same algorithm with no dependency, since crates.io is not
//! reachable from the build. The output cap only exists so a hostile file
//! cannot fill memory: a resume's document.xml is a few megabytes at most.

/// The most bytes one inflated entry may produce.
const LIMIT: usize = 512 * 1024 * 1024;

struct BitReader<'a> {
    data: &'a [u8],
    /// The next bit to read, counted from the start of `data`.
    bit: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> BitReader<'a> {
        BitReader { data, bit: 0 }
    }

    /// How many whole bytes are left after the current bit position.
    fn byte_pos(&self) -> usize {
        self.bit / 8
    }

    fn align(&mut self) {
        self.bit = (self.bit + 7) & !7;
    }

    fn bits(&mut self, count: u32) -> Result<u32, ()> {
        if count > 32 || self.bit + count as usize > self.data.len() * 8 {
            return Err(());
        }
        let mut value: u32 = 0;
        for i in 0..count {
            let byte = self.data[(self.bit + i as usize) / 8];
            let bit = (byte >> ((self.bit + i as usize) % 8)) & 1;
            value |= (bit as u32) << i;
        }
        self.bit += count as usize;
        Ok(value)
    }

    /// A Huffman symbol, decoded from at most fifteen bits.
    fn symbol(&mut self, tree: &Huffman) -> Result<u16, ()> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=15 {
            code |= self.bits(1)? as i32;
            let count = tree.count[len as usize] as i32;
            if code - count < first {
                return Ok(tree.symbol[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(())
    }
}

/// A canonical Huffman table, in the counts-and-symbols form zlib uses.
struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
}

/// How strict the completeness check is; see [`Huffman::new`].
#[derive(Clone, Copy)]
enum Mode {
    Complete,
    Lenient,
    Unchecked,
}

impl Huffman {
    /// Builds a table. [`Mode::Complete`] is for the code-length tree,
    /// [`Mode::Lenient`] for the literal/length and distance trees (zlib
    /// accepts a code with a single one-bit symbol there, and nothing else
    /// incomplete), and [`Mode::Unchecked`] for the fixed trees, which the
    /// format defines and zlib never validates.
    fn new(lengths: &[u8], mode: Mode) -> Result<Huffman, ()> {
        let mut count = [0u16; 16];
        for &len in lengths {
            if len as usize > 15 {
                return Err(());
            }
            count[len as usize] += 1;
        }
        if count[0] as usize == lengths.len() {
            // No symbols: a distance tree may legitimately be empty.
            return Ok(Huffman {
                count,
                symbol: Vec::new(),
            });
        }
        // An over-subscribed code is a broken stream; an incomplete one is
        // only allowed when its longest code is a single bit.
        let mut left: i32 = 1;
        let mut max = 0;
        for (len, &used) in count.iter().enumerate().skip(1).take(15) {
            left <<= 1;
            left -= used as i32;
            if left < 0 {
                return Err(());
            }
            if used > 0 {
                max = len;
            }
        }
        if left > 0 {
            match mode {
                Mode::Complete => return Err(()),
                Mode::Lenient => {
                    if max != 1 {
                        return Err(());
                    }
                }
                Mode::Unchecked => {}
            }
        }
        // One past the longest code, so `offsets[len + 1]` for len = 15 fits.
        let mut offsets = [0u16; 17];
        for len in 1..=15 {
            offsets[len + 1] = offsets[len] + count[len];
        }
        let mut symbol = vec![0u16; lengths.len()];
        for (sym, &len) in lengths.iter().enumerate() {
            if len != 0 {
                symbol[offsets[len as usize] as usize] = sym as u16;
                offsets[len as usize] += 1;
            }
        }
        Ok(Huffman { count, symbol })
    }
}

fn fixed_trees() -> (Huffman, Huffman) {
    let mut literal = [0u8; 288];
    for (i, len) in literal.iter_mut().enumerate() {
        *len = match i {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let distance = [5u8; 30];
    (
        Huffman::new(&literal, Mode::Unchecked).expect("the fixed literal lengths are buildable"),
        Huffman::new(&distance, Mode::Unchecked).expect("the fixed distance lengths are buildable"),
    )
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order the code-length code lengths arrive in, in a dynamic block.
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Inflates a raw DEFLATE stream (no zlib or gzip header).
pub(crate) fn inflate(data: &[u8]) -> Result<Vec<u8>, ()> {
    let mut reader = BitReader::new(data);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = reader.bits(1)?;
        let kind = reader.bits(2)?;
        match kind {
            0 => {
                reader.align();
                let pos = reader.byte_pos();
                if pos + 4 > data.len() {
                    return Err(());
                }
                let len = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
                let nlen = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
                if len ^ 0xFFFF != nlen || pos + 4 + len > data.len() {
                    return Err(());
                }
                if out.len() + len > LIMIT {
                    return Err(());
                }
                out.extend_from_slice(&data[pos + 4..pos + 4 + len]);
                reader.bit = (pos + 4 + len) * 8;
            }
            1 | 2 => {
                let (literal, distance) = if kind == 1 {
                    fixed_trees()
                } else {
                    read_dynamic_trees(&mut reader)?
                };
                inflate_block(&mut reader, &literal, &distance, &mut out)?;
            }
            _ => return Err(()),
        }
        if last == 1 {
            break;
        }
    }
    Ok(out)
}

fn read_dynamic_trees(reader: &mut BitReader) -> Result<(Huffman, Huffman), ()> {
    let hlit = reader.bits(5)? as usize + 257;
    let hdist = reader.bits(5)? as usize + 1;
    let hclen = reader.bits(4)? as usize + 4;
    if hlit > 288 || hdist > 30 {
        return Err(());
    }
    let mut code_lengths = [0u8; 19];
    for i in 0..hclen {
        code_lengths[CODE_LENGTH_ORDER[i]] = reader.bits(3)? as u8;
    }
    let code_tree = Huffman::new(&code_lengths, Mode::Complete)?;
    let mut lengths = vec![0u8; hlit + hdist];
    let mut i = 0;
    while i < lengths.len() {
        let sym = reader.symbol(&code_tree)?;
        match sym {
            0..=15 => {
                lengths[i] = sym as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return Err(());
                }
                let previous = lengths[i - 1];
                let repeat = 3 + reader.bits(2)? as usize;
                for _ in 0..repeat {
                    if i >= lengths.len() {
                        return Err(());
                    }
                    lengths[i] = previous;
                    i += 1;
                }
            }
            17 => {
                let repeat = 3 + reader.bits(3)? as usize;
                i += repeat;
                if i > lengths.len() {
                    return Err(());
                }
            }
            18 => {
                let repeat = 11 + reader.bits(7)? as usize;
                i += repeat;
                if i > lengths.len() {
                    return Err(());
                }
            }
            _ => return Err(()),
        }
    }
    let literal = Huffman::new(&lengths[..hlit], Mode::Lenient)?;
    let distance = Huffman::new(&lengths[hlit..], Mode::Lenient)?;
    Ok((literal, distance))
}

fn inflate_block(
    reader: &mut BitReader,
    literal: &Huffman,
    distance: &Huffman,
    out: &mut Vec<u8>,
) -> Result<(), ()> {
    loop {
        let sym = reader.symbol(literal)?;
        match sym {
            0..=255 => {
                if out.len() >= LIMIT {
                    return Err(());
                }
                out.push(sym as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let index = sym as usize - 257;
                let length =
                    LENGTH_BASE[index] as usize + reader.bits(LENGTH_EXTRA[index] as u32)? as usize;
                let dist_sym = reader.symbol(distance)? as usize;
                if dist_sym >= DISTANCE_BASE.len() {
                    return Err(());
                }
                let dist = DISTANCE_BASE[dist_sym] as usize
                    + reader.bits(DISTANCE_EXTRA[dist_sym] as u32)? as usize;
                if dist > out.len() || out.len() + length > LIMIT {
                    return Err(());
                }
                let from = out.len() - dist;
                for i in 0..length {
                    let byte = out[from + i];
                    out.push(byte);
                }
            }
            _ => return Err(()),
        }
    }
}
