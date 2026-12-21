//! The primitives the Electron store's file format needs.
//!
//! `electron-store` writes its file with `conf`, which encrypts the JSON with
//! AES-256-CBC under a key derived with PBKDF2-HMAC-SHA512. For the Rust app
//! to import an existing store it has to read that format, and the core has no
//! third-party dependencies, so SHA-256, SHA-512, HMAC, PBKDF2 and the AES
//! block cipher are implemented here. The tests at the bottom of this file
//! check them against vectors `node:crypto` produced, and
//! `tests/store_parity.rs` reads whole files written by `conf`.

use std::fmt;

/// What went wrong while decrypting or decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoError {
    /// The ciphertext is not a whole number of blocks.
    BadLength,
    /// The padding at the end of the plaintext is not PKCS#7.
    BadPadding,
    /// The text is not hexadecimal, or has an odd number of digits.
    BadHex,
    /// The plaintext is not UTF-8.
    BadUtf8,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            CryptoError::BadLength => "the ciphertext is not a whole number of blocks",
            CryptoError::BadPadding => "the padding is not PKCS#7",
            CryptoError::BadHex => "the text is not hexadecimal",
            CryptoError::BadUtf8 => "the text is not UTF-8",
        };
        f.write_str(text)
    }
}

impl std::error::Error for CryptoError {}

// --- SHA-256 ---------------------------------------------------------------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn compress256(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (i, word) in w.iter_mut().take(16).enumerate() {
        *word = u32::from_be_bytes([
            block[4 * i],
            block[4 * i + 1],
            block[4 * i + 2],
            block[4 * i + 3],
        ]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K256[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(v);
    }
}

/// The SHA-256 digest of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let (blocks, rest) = data.as_chunks::<64>();
    for block in blocks {
        compress256(&mut state, block);
    }
    let mut tail = [0u8; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let total = if rest.len() < 56 { 64 } else { 128 };
    let bits = (data.len() as u64).wrapping_mul(8);
    tail[total - 8..total].copy_from_slice(&bits.to_be_bytes());
    let (blocks, _) = tail[..total].as_chunks::<64>();
    for block in blocks {
        compress256(&mut state, block);
    }
    let mut digest = [0u8; 32];
    let (chunks, _) = digest.as_chunks_mut::<4>();
    for (chunk, word) in chunks.iter_mut().zip(state) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    digest
}

// --- SHA-512 ---------------------------------------------------------------

const K512: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

fn compress512(state: &mut [u64; 8], block: &[u8; 128]) {
    let mut w = [0u64; 80];
    for (i, word) in w.iter_mut().take(16).enumerate() {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&block[8 * i..8 * i + 8]);
        *word = u64::from_be_bytes(bytes);
    }
    for i in 16..80 {
        let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
        let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (i, word) in w.iter().enumerate() {
        let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
        let ch = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K512[i])
            .wrapping_add(*word);
        let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(v);
    }
}

/// The SHA-512 digest of `data`.
pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut state: [u64; 8] = [
        0x6a09e667f3bcc908,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    let (blocks, rest) = data.as_chunks::<128>();
    for block in blocks {
        compress512(&mut state, block);
    }
    let mut tail = [0u8; 256];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let total = if rest.len() < 112 { 128 } else { 256 };
    let bits = (data.len() as u128) * 8;
    tail[total - 16..total].copy_from_slice(&bits.to_be_bytes());
    let (blocks, _) = tail[..total].as_chunks::<128>();
    for block in blocks {
        compress512(&mut state, block);
    }
    let mut digest = [0u8; 64];
    let (chunks, _) = digest.as_chunks_mut::<8>();
    for (chunk, word) in chunks.iter_mut().zip(state) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    digest
}

// --- HMAC and PBKDF2 -------------------------------------------------------

/// HMAC with SHA-512.
pub fn hmac_sha512(key: &[u8], message: &[u8]) -> [u8; 64] {
    const BLOCK: usize = 128;
    let mut padded = [0u8; BLOCK];
    if key.len() > BLOCK {
        padded[..64].copy_from_slice(&sha512(key));
    } else {
        padded[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(BLOCK + message.len());
    inner.extend(padded.iter().map(|b| b ^ 0x36));
    inner.extend_from_slice(message);
    let inner = sha512(&inner);
    let mut outer = Vec::with_capacity(BLOCK + inner.len());
    outer.extend(padded.iter().map(|b| b ^ 0x5c));
    outer.extend_from_slice(&inner);
    sha512(&outer)
}

/// PBKDF2 with HMAC-SHA-512, as `crypto.pbkdf2Sync(..., 'sha512')` computes it.
pub fn pbkdf2_sha512(password: &[u8], salt: &[u8], iterations: u32, length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(length);
    let mut block: u32 = 1;
    while out.len() < length {
        let mut salted = Vec::with_capacity(salt.len() + 4);
        salted.extend_from_slice(salt);
        salted.extend_from_slice(&block.to_be_bytes());
        let mut u = hmac_sha512(password, &salted);
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_sha512(password, &u);
            for (t, u) in t.iter_mut().zip(u.iter()) {
                *t ^= u;
            }
        }
        out.extend_from_slice(&t);
        block = block.wrapping_add(1);
    }
    out.truncate(length);
    out
}

// --- AES -------------------------------------------------------------------

/// Multiplies two bytes in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1.
const fn mul(a: u8, b: u8) -> u8 {
    let mut a = a;
    let mut b = b;
    let mut product = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            product ^= a;
        }
        a = (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 };
        b >>= 1;
    }
    product
}

/// The AES substitution box, computed from its definition rather than typed
/// out: the multiplicative inverse in GF(2^8), then the affine transform.
const SBOX: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let x = i as u8;
        let mut inverse = 0u8;
        if x != 0 {
            // x^254 is the inverse of x.
            let mut base = x;
            let mut exponent = 254;
            inverse = 1;
            while exponent > 0 {
                if exponent & 1 != 0 {
                    inverse = mul(inverse, base);
                }
                base = mul(base, base);
                exponent >>= 1;
            }
        }
        table[i] = inverse
            ^ inverse.rotate_left(1)
            ^ inverse.rotate_left(2)
            ^ inverse.rotate_left(3)
            ^ inverse.rotate_left(4)
            ^ 0x63;
        i += 1;
    }
    table
};

const INV_SBOX: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        table[SBOX[i] as usize] = i as u8;
        i += 1;
    }
    table
};

const ROUNDS: usize = 14;

/// The round keys of an AES-256 key.
fn expand_key(key: &[u8; 32]) -> [[u8; 16]; ROUNDS + 1] {
    const WORDS: usize = 4 * (ROUNDS + 1);
    let mut words = [[0u8; 4]; WORDS];
    for (i, word) in words.iter_mut().take(8).enumerate() {
        word.copy_from_slice(&key[4 * i..4 * i + 4]);
    }
    let mut rcon: u8 = 1;
    for i in 8..WORDS {
        let mut temp = words[i - 1];
        if i % 8 == 0 {
            temp = [
                SBOX[temp[1] as usize] ^ rcon,
                SBOX[temp[2] as usize],
                SBOX[temp[3] as usize],
                SBOX[temp[0] as usize],
            ];
            rcon = mul(rcon, 2);
        } else if i % 8 == 4 {
            temp = [
                SBOX[temp[0] as usize],
                SBOX[temp[1] as usize],
                SBOX[temp[2] as usize],
                SBOX[temp[3] as usize],
            ];
        }
        for j in 0..4 {
            words[i][j] = words[i - 8][j] ^ temp[j];
        }
    }
    let mut keys = [[0u8; 16]; ROUNDS + 1];
    for (round, round_key) in keys.iter_mut().enumerate() {
        let (columns, _) = round_key.as_chunks_mut::<4>();
        for (index, column) in columns.iter_mut().enumerate() {
            column.copy_from_slice(&words[4 * round + index]);
        }
    }
    keys
}

fn add_round_key(state: &mut [u8; 16], round_key: &[u8; 16]) {
    for (s, k) in state.iter_mut().zip(round_key.iter()) {
        *s ^= k;
    }
}

fn inv_shift_rows(state: &mut [u8; 16]) {
    for r in 1..4 {
        let row = [state[r], state[r + 4], state[r + 8], state[r + 12]];
        for c in 0..4 {
            state[r + 4 * c] = row[(c + 4 - r) % 4];
        }
    }
}

fn inv_sub_bytes(state: &mut [u8; 16]) {
    for byte in state.iter_mut() {
        *byte = INV_SBOX[*byte as usize];
    }
}

fn inv_mix_columns(state: &mut [u8; 16]) {
    let (columns, _) = state.as_chunks_mut::<4>();
    for column in columns {
        let [a, b, c, d] = *column;
        column[0] = mul(a, 14) ^ mul(b, 11) ^ mul(c, 13) ^ mul(d, 9);
        column[1] = mul(a, 9) ^ mul(b, 14) ^ mul(c, 11) ^ mul(d, 13);
        column[2] = mul(a, 13) ^ mul(b, 9) ^ mul(c, 14) ^ mul(d, 11);
        column[3] = mul(a, 11) ^ mul(b, 13) ^ mul(c, 9) ^ mul(d, 14);
    }
}

/// Decrypts one 16-byte block with AES-256.
pub fn aes256_decrypt_block(key: &[u8; 32], block: &[u8; 16]) -> [u8; 16] {
    let keys = expand_key(key);
    let mut state = *block;
    add_round_key(&mut state, &keys[ROUNDS]);
    for round in (1..ROUNDS).rev() {
        inv_shift_rows(&mut state);
        inv_sub_bytes(&mut state);
        add_round_key(&mut state, &keys[round]);
        inv_mix_columns(&mut state);
    }
    inv_shift_rows(&mut state);
    inv_sub_bytes(&mut state);
    add_round_key(&mut state, &keys[0]);
    state
}

/// Decrypts `data` with AES-256-CBC and removes its PKCS#7 padding.
pub fn aes256_cbc_decrypt(
    key: &[u8; 32],
    iv: &[u8; 16],
    data: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if data.is_empty() || !data.len().is_multiple_of(16) {
        return Err(CryptoError::BadLength);
    }
    let mut previous = *iv;
    let mut out = Vec::with_capacity(data.len());
    let (blocks, _) = data.as_chunks::<16>();
    for block in blocks {
        let plain = aes256_decrypt_block(key, block);
        out.extend(plain.iter().zip(previous.iter()).map(|(p, x)| p ^ x));
        previous = *block;
    }
    let pad = usize::from(out[out.len() - 1]);
    let padding = &out[out.len() - pad.min(out.len())..];
    if pad == 0 || pad > 16 || padding.iter().any(|&byte| usize::from(byte) != pad) {
        return Err(CryptoError::BadPadding);
    }
    out.truncate(out.len() - pad);
    Ok(out)
}

// --- Hex -------------------------------------------------------------------

/// Decodes hexadecimal text, with or without a `0x` prefix.
pub fn hex_decode(text: &str) -> Result<Vec<u8>, CryptoError> {
    let text = text.strip_prefix("0x").unwrap_or(text);
    let digits: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .map(|byte| match byte {
            b'0'..=b'9' => Ok(byte - b'0'),
            b'a'..=b'f' => Ok(byte - b'a' + 10),
            b'A'..=b'F' => Ok(byte - b'A' + 10),
            _ => Err(CryptoError::BadHex),
        })
        .collect::<Result<Vec<u8>, CryptoError>>()?;
    if !digits.len().is_multiple_of(2) {
        return Err(CryptoError::BadHex);
    }
    let (pairs, _) = digits.as_chunks::<2>();
    Ok(pairs.iter().map(|pair| pair[0] << 4 | pair[1]).collect())
}

/// Encodes bytes as lower-case hexadecimal.
pub fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(text: &str) -> Vec<u8> {
        hex_decode(text).unwrap_or_else(|err| panic!("{text}: {err}"))
    }

    #[test]
    fn sha256_matches_the_published_vectors() {
        assert_eq!(
            hex_encode(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_encode(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // Two blocks: the length crosses into the padding's second block.
        assert_eq!(
            hex_encode(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex_encode(&sha256(&[b'a'; 1000])),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn sha512_matches_the_published_vectors() {
        assert_eq!(
            hex_encode(&sha512(b"")),
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
             47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );
        assert_eq!(
            hex_encode(&sha512(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(
            hex_encode(&sha512(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            )),
            "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018\
             501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909"
        );
    }

    #[test]
    fn hmac_sha512_matches_rfc_4231() {
        let key = [0x0b; 20];
        assert_eq!(
            hex_encode(&hmac_sha512(&key, b"Hi There")),
            "87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cde\
             daa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854"
        );
        assert_eq!(
            hex_encode(&hmac_sha512(b"Jefe", b"what do ya want for nothing?")),
            "164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea250554\
             9758bf75c05a994a6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737"
        );
        // A key longer than the block is hashed first.
        let long = [0xaa; 131];
        let message = b"Test Using Larger Than Block-Size Key - Hash Key First";
        assert_eq!(
            hex_encode(&hmac_sha512(&long, message)),
            "80b24263c7c1a3ebb71493c1dd7be8b49b46d1f41b4aeec1121b013783f8f352\
             6b56d037e05f2598bd0fd2215d6a1e5295e64f73f63f0aec8b915a985d786598"
        );
    }

    #[test]
    fn pbkdf2_sha512_matches_node() {
        assert_eq!(
            hex_encode(&pbkdf2_sha512(b"password", b"salt", 1, 64)),
            "867f70cf1ade02cff3752599a3a53dc4af34c7a669815ae5d513554e1c8cf252\
             c02d470a285a0501bad999bfe943c08f050235d7d68b1da55e63f73b60a57fce"
        );
        assert_eq!(
            hex_encode(&pbkdf2_sha512(b"password", b"salt", 2, 64)),
            "e1d9c16aa681708a45f5c7c4e215ceb66e011a2e9f0040713f18aefdb866d53c\
             f76cab2868a39b9f7840edce4fef5a82be67335c77a6068e04112754f27ccf4e"
        );
        // The key conf derives for a store file, and a length that is not a
        // multiple of the digest size.
        assert_eq!(
            hex_encode(&pbkdf2_sha512(
                b"cloakiq-secure-key-v1",
                b"0123456789abcdef",
                10_000,
                40
            )),
            "5dd8609fb02516875377054f2e1b09bad4e0a53cc3741708f1fe73359a246c7\
             050fa4c65dc5b2107"
        );
        assert!(pbkdf2_sha512(b"x", b"y", 1, 0).is_empty());
    }

    #[test]
    fn the_substitution_box_has_its_known_values() {
        assert_eq!(SBOX[0], 0x63);
        assert_eq!(SBOX[1], 0x7c);
        assert_eq!(SBOX[0x53], 0xed);
        assert_eq!(SBOX[0xff], 0x16);
        for (i, value) in INV_SBOX.iter().enumerate() {
            assert_eq!(SBOX[usize::from(*value)], i as u8);
        }
    }

    #[test]
    fn aes256_decrypts_the_fips_197_vector() {
        let key: [u8; 32] =
            unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
                .try_into()
                .unwrap_or([0; 32]);
        let cipher: [u8; 16] = unhex("8ea2b7ca516745bfeafc49904b496089")
            .try_into()
            .unwrap_or([0; 16]);
        let plain = aes256_decrypt_block(&key, &cipher);
        assert_eq!(hex_encode(&plain), "00112233445566778899aabbccddeeff");
    }

    #[test]
    fn cbc_chains_the_blocks_and_strips_the_padding() {
        let key = [7u8; 32];
        let iv = [3u8; 16];
        // Two blocks that decrypt to the same plain block are the same cipher
        // block, so the second comes out as the first XOR the IV.
        let plain = b"0123456789abcdef";
        // `padded` is only read by the loop below.
        #[allow(clippy::redundant_clone)]
        let mut padded = plain.to_vec();
        padded.extend_from_slice(&[16; 16]);
        // Build the ciphertext by decrypting the padded plaintext block-wise
        // (decryption of a block is its own inverse only for the round
        // structure, so the blocks are produced with the key schedule).
        let keys = expand_key(&key);
        let mut cipher = Vec::new();
        let mut previous = iv;
        let (blocks, _) = padded.as_chunks::<16>();
        for block in blocks {
            let mut state: [u8; 16] = *block;
            for (s, p) in state.iter_mut().zip(previous.iter()) {
                *s ^= p;
            }
            add_round_key(&mut state, &keys[0]);
            for round_key in keys.iter().take(ROUNDS).skip(1) {
                // The forward cipher, written out for the test.
                for byte in state.iter_mut() {
                    *byte = SBOX[*byte as usize];
                }
                shift_rows(&mut state);
                mix_columns(&mut state);
                add_round_key(&mut state, round_key);
            }
            for byte in state.iter_mut() {
                *byte = SBOX[*byte as usize];
            }
            shift_rows(&mut state);
            add_round_key(&mut state, &keys[ROUNDS]);
            cipher.extend_from_slice(&state);
            previous = state;
        }
        // The second block is all padding, so it is stripped.
        assert_eq!(aes256_cbc_decrypt(&key, &iv, &cipher), Ok(plain.to_vec()));
        assert_eq!(
            aes256_cbc_decrypt(&key, &iv, &cipher[..15]),
            Err(CryptoError::BadLength)
        );
        let mut wrong = cipher.clone();
        wrong[31] ^= 1;
        assert_eq!(
            aes256_cbc_decrypt(&key, &iv, &wrong),
            Err(CryptoError::BadPadding)
        );
        assert_eq!(
            aes256_cbc_decrypt(&key, &iv, &[]),
            Err(CryptoError::BadLength)
        );
    }

    fn shift_rows(state: &mut [u8; 16]) {
        for r in 1..4 {
            let row = [state[r], state[r + 4], state[r + 8], state[r + 12]];
            for c in 0..4 {
                state[r + 4 * c] = row[(c + r) % 4];
            }
        }
    }

    fn mix_columns(state: &mut [u8; 16]) {
        let (columns, _) = state.as_chunks_mut::<4>();
        for column in columns {
            let [a, b, c, d] = *column;
            column[0] = mul(a, 2) ^ mul(b, 3) ^ c ^ d;
            column[1] = a ^ mul(b, 2) ^ mul(c, 3) ^ d;
            column[2] = a ^ b ^ mul(c, 2) ^ mul(d, 3);
            column[3] = mul(a, 3) ^ b ^ c ^ mul(d, 2);
        }
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(hex_encode(&unhex("00ff10")), "00ff10");
        assert_eq!(hex_encode(&unhex("0xDEADbeef")), "deadbeef");
        assert_eq!(hex_decode("abc"), Err(CryptoError::BadHex));
        assert_eq!(hex_decode("zz"), Err(CryptoError::BadHex));
    }
}
