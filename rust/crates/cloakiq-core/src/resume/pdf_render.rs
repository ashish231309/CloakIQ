//! Rendering a PDF page to a JPEG — the `renderPdfPageToJpeg` of the
//! Electron app's `src/lib/resume/extract.ts`, for scans whose text layer is
//! too thin to read. The page's content streams run through the same
//! interpreter the text pass uses; image XObjects are painted onto a white
//! canvas instead of skipped, and the canvas is scaled the way
//! `getViewport({ scale })` sizes it. Paths and glyphs are not painted —
//! they carry no weight for the vision step that consumes these pages.

use super::img::{ccitt, jpeg, Rgb};
use super::pdf_content::render_run;
use super::pdf_read::{apply_filter, stream_data, Dict, Obj, Page, Pdf};
use super::{ErrorCode, ResumeError, BAD_PDF, IMAGE_JPEG_QUALITY, IMAGE_LONG_SIDE};

/// The canvas an image XObject lands on, in unrotated page space.
pub(crate) struct Painter {
    canvas: Rgb,
    /// The viewport transform: page units to canvas pixels, applied outside
    /// the content stream's own matrix.
    view: [f64; 6],
}

impl Painter {
    /// `Do` on an image XObject. Anything that cannot be read is left
    /// unpainted — a blank patch, the way a missing image shows in pdf.js.
    pub(crate) fn paint_image(
        &mut self,
        pdf: &Pdf,
        dict: &Dict,
        raw: &[u8],
        ctm: &[f64; 6],
        fill: [f64; 3],
    ) {
        let Some(image) = decode_image(pdf, dict, raw) else {
            return;
        };
        let image_matrix = match dict.get("Matrix") {
            Some(Obj::Array(items)) if items.len() == 6 => {
                let mut m = [0.0f64; 6];
                for (slot, item) in m.iter_mut().zip(items) {
                    *slot = match item {
                        Obj::Int(value) => *value as f64,
                        Obj::Real(value) => *value,
                        _ => 0.0,
                    };
                }
                m
            }
            _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        };
        // Innermost first: the image's own matrix, then the content's CTM,
        // then the viewport — my `transform(a, b)` applies `a` then `b`.
        let inner = transform(&image_matrix, ctm);
        let full = transform(&inner, &self.view);
        match image {
            Decoded::Color(rgb, alpha) => blit(&mut self.canvas, &rgb, alpha.as_deref(), &full),
            Decoded::Mask {
                bits,
                width,
                height,
                inverted,
            } => {
                let rgb = mask_image(&bits, width, height, inverted, fill);
                blit(&mut self.canvas, &rgb, None, &full);
            }
        }
    }
}

/// An image XObject read into pixels, or its mask form.
enum Decoded {
    /// Colour samples with an optional alpha plane (from an `/SMask`).
    Color(Rgb, Option<Vec<u8>>),
    /// A 1-bit image mask: paint where the bit says so, in the fill colour.
    Mask {
        bits: Vec<u8>,
        width: usize,
        height: usize,
        inverted: bool,
    },
}

/// Composition in the `Util.transform` sense: `a` applied first, `b` outer.
fn transform(a: &[f64; 6], b: &[f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

/// Reads an image XObject's samples into pixels: filters first, then the
/// colour code. `None` means "not an image this renderer can place".
fn decode_image(pdf: &Pdf, dict: &Dict, raw: &[u8]) -> Option<Decoded> {
    let width = usize_key(dict, "Width")?;
    let height = usize_key(dict, "Height")?;
    if width == 0 || height == 0 || width > 20_000 || height > 20_000 {
        return None;
    }

    let mut jpeg_bytes: Option<Vec<u8>> = None;
    let mut fax_bytes: Option<(Vec<u8>, ccitt::Params)> = None;
    let walked = walk_filters(dict, raw, &mut |filter, param, data| match filter {
        "DCTDecode" | "DCT" => {
            jpeg_bytes = Some(data.to_vec());
            Ok(data.to_vec())
        }
        "CCITTFaxDecode" | "CCF" => {
            fax_bytes = Some((data.to_vec(), fax_params(param, width)));
            Ok(data.to_vec())
        }
        // Formats this renderer does not carry: leave the patch blank.
        "JPXDecode" | "JBIG2Decode" => Err(()),
        _ => apply_filter(filter, param, data).map_err(|_| ()),
    })
    .ok()?;

    if let Some(bytes) = jpeg_bytes {
        let rgb = jpeg::decode(&bytes).ok()?;
        return Some(Decoded::Color(rgb, smask_alpha(pdf, dict, width, height)));
    }
    if let Some((bytes, params)) = fax_bytes {
        let bits = ccitt::decode(&bytes, &params)?;
        if is_image_mask(dict) {
            return Some(Decoded::Mask {
                bits,
                width,
                height,
                inverted: decode_inverts(dict),
            });
        }
        // A fax stream holds 1-bit samples; the colour code sees them packed.
        return finish_samples(pdf, dict, &bits, width, height, 1);
    }
    let bits = usize_key(dict, "BitsPerComponent").unwrap_or(8);
    finish_samples(pdf, dict, &walked, width, height, bits)
}

/// Runs a stream's filters in order, leaving the plain bytes.
#[allow(clippy::type_complexity)] // a stream pipeline step is one long callback
fn walk_filters(
    dict: &Dict,
    raw: &[u8],
    step: &mut dyn FnMut(&str, Option<&Dict>, &[u8]) -> Result<Vec<u8>, ()>,
) -> Result<Vec<u8>, ()> {
    let filters: Vec<String> = match dict.get("Filter") {
        Some(Obj::Name(name)) => vec![name.clone()],
        Some(Obj::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Obj::Name(name) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let params: Vec<Option<Dict>> = match dict.get("DecodeParms") {
        Some(Obj::Dict(param)) => vec![Some(param.clone())],
        Some(Obj::Array(items)) => items
            .iter()
            .map(|item| match item {
                Obj::Dict(param) => Some(param.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut data = raw.to_vec();
    for (index, filter) in filters.iter().enumerate() {
        let param = params.get(index).cloned().flatten();
        data = step(filter, param.as_ref(), &data)?;
    }
    Ok(data)
}

fn fax_params(param: Option<&Dict>, width: usize) -> ccitt::Params {
    let mut params = ccitt::Params::default();
    if let Some(param) = param {
        if let Some(Obj::Int(value)) = param.get("K") {
            params.k = *value as i32;
        }
        if let Some(Obj::Bool(value)) = param.get("EndOfLine") {
            params.end_of_line = *value;
        }
        if let Some(Obj::Bool(value)) = param.get("EncodedByteAlign") {
            params.byte_align = *value;
        }
        if let Some(Obj::Int(value)) = param.get("Columns") {
            if *value > 0 {
                params.columns = *value as usize;
            }
        }
        if let Some(Obj::Int(value)) = param.get("Rows") {
            if *value > 0 {
                params.rows = *value as usize;
            }
        }
        if let Some(Obj::Bool(value)) = param.get("EndOfBlock") {
            params.end_of_block = *value;
        }
        if let Some(Obj::Bool(value)) = param.get("BlackIs1") {
            params.black_is1 = *value;
        }
    }
    if param.and_then(|p| p.get("Columns")).is_none() {
        params.columns = width;
    }
    params
}

fn is_image_mask(dict: &Dict) -> bool {
    matches!(dict.get("ImageMask"), Some(Obj::Bool(true)))
}

/// Whether `/Decode` inverts a mask's bits (its first entry is 1).
fn decode_inverts(dict: &Dict) -> bool {
    match dict.get("Decode") {
        Some(Obj::Array(items)) => match items.first() {
            Some(Obj::Int(1)) => true,
            Some(Obj::Real(value)) => *value >= 1.0,
            _ => false,
        },
        _ => false,
    }
}

/// Unpacks raw samples through the colour code into pixels.
fn finish_samples(
    pdf: &Pdf,
    dict: &Dict,
    samples: &[u8],
    width: usize,
    height: usize,
    bits: usize,
) -> Option<Decoded> {
    if is_image_mask(dict) {
        return Some(Decoded::Mask {
            bits: samples.to_vec(),
            width,
            height,
            inverted: decode_inverts(dict),
        });
    }
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let colour = dict
        .get("ColorSpace")
        .map(|value| pdf.resolve(value).clone());
    let components = components_of(pdf, colour.as_ref())?;
    let stride = (width * components * bits).div_ceil(8);
    // A short stream paints what it holds; white fills the rest.
    let mut samples = samples.to_vec();
    samples.resize(stride * height, 0xFF);

    let lookup = match colour.as_ref() {
        Some(Obj::Array(items)) if matches!(items.first(), Some(Obj::Name(name)) if name == "Indexed") => {
            Some(indexed_lookup(pdf, items)?)
        }
        _ => None,
    };
    let decode = decode_array(dict);
    let normalise = |value: f64, slot: usize| -> f64 {
        let mut value = value;
        if let Some(range) = &decode {
            if let Some((low, high)) = range.get(slot) {
                if high != low {
                    value = (value - low) / (high - low);
                }
            }
        }
        value.clamp(0.0, 1.0)
    };

    let mut rgb = Rgb::white(width as u32, height as u32);
    for y in 0..height {
        let row_bit = y * stride * 8;
        for x in 0..width {
            let base = row_bit + x * components * bits;
            let at = |component: usize| sample(&samples, base + component * bits, bits);
            let pixel = if let Some(lookup) = &lookup {
                let index = (normalise(at(0), 0) * 255.0).round().clamp(0.0, 255.0) as usize;
                *lookup.get(index).or_else(|| lookup.last())?
            } else {
                match components {
                    1 => {
                        let g = (normalise(at(0), 0) * 255.0).round() as u8;
                        [g, g, g]
                    }
                    3 => [
                        (normalise(at(0), 0) * 255.0).round() as u8,
                        (normalise(at(1), 1) * 255.0).round() as u8,
                        (normalise(at(2), 2) * 255.0).round() as u8,
                    ],
                    4 => {
                        let c = normalise(at(0), 0);
                        let m = normalise(at(1), 1);
                        let yv = normalise(at(2), 2);
                        let k = normalise(at(3), 3);
                        [
                            ((1.0 - (c + k).min(1.0)) * 255.0).round() as u8,
                            ((1.0 - (m + k).min(1.0)) * 255.0).round() as u8,
                            ((1.0 - (yv + k).min(1.0)) * 255.0).round() as u8,
                        ]
                    }
                    _ => return None,
                }
            };
            rgb.set_pixel(x as u32, y as u32, pixel);
        }
    }
    Some(Decoded::Color(rgb, smask_alpha(pdf, dict, width, height)))
}

/// One sample starting at `bit` — every depth addresses from the bit, so
/// packed 1/2/4-bit pages land on the right pixel.
fn sample(data: &[u8], bit: usize, bits: usize) -> f64 {
    let max = ((1u32 << bits.min(16)) - 1) as f64;
    let raw = match bits {
        16 => {
            let high = data.get(bit / 8).copied().unwrap_or(0) as u32;
            let low = data.get(bit / 8 + 1).copied().unwrap_or(0) as u32;
            (high << 8) | low
        }
        8 => data.get(bit / 8).copied().unwrap_or(0) as u32,
        1 | 2 | 4 => {
            let byte = data.get(bit / 8).copied().unwrap_or(0) as u32;
            let shift = (8 - bits - (bit % 8)) as u32;
            let mask = (1u32 << bits) - 1;
            (byte >> shift) & mask
        }
        _ => 0,
    };
    raw as f64 / max
}

/// An image mask's colour: the fill colour where the mask says paint.
fn mask_image(bits: &[u8], width: usize, height: usize, inverted: bool, fill: [f64; 3]) -> Rgb {
    let mut rgb = Rgb::white(width as u32, height as u32);
    let colour = [
        (fill[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (fill[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (fill[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    let stride = width.div_ceil(8);
    for y in 0..height {
        for x in 0..width {
            let byte = bits.get(y * stride + x / 8).copied().unwrap_or(0);
            let bit = (byte >> (7 - (x % 8))) & 1;
            let paint = if inverted { bit == 1 } else { bit == 0 };
            if paint {
                rgb.set_pixel(x as u32, y as u32, colour);
            }
        }
    }
    rgb
}

/// The `/SMask` of an image as an alpha plane; `None` when there is none
/// or it cannot be read (a blank patch beats a dropped page).
fn smask_alpha(pdf: &Pdf, dict: &Dict, width: usize, height: usize) -> Option<Vec<u8>> {
    let value = dict.get("SMask")?;
    let resolved = pdf.resolve(value).clone();
    let Obj::Stream(sdict, sraw) = resolved else {
        return None;
    };
    let mut jpeg_bytes: Option<Vec<u8>> = None;
    let walked = walk_filters(&sdict, &sraw, &mut |filter, param, data| match filter {
        "DCTDecode" | "DCT" => {
            jpeg_bytes = Some(data.to_vec());
            Ok(data.to_vec())
        }
        "JPXDecode" | "JBIG2Decode" => Err(()),
        _ => apply_filter(filter, param, data).map_err(|_| ()),
    })
    .ok()?;

    let (sw, sh, samples, bits) = if let Some(bytes) = jpeg_bytes {
        let image = jpeg::decode(&bytes).ok()?;
        let mut gray = Vec::with_capacity(image.rgb.len() / 3);
        for pixel in image.rgb.as_chunks::<3>().0 {
            gray.push(
                (0.2126 * f64::from(pixel[0])
                    + 0.7152 * f64::from(pixel[1])
                    + 0.0722 * f64::from(pixel[2]))
                .round() as u8,
            );
        }
        (image.width as usize, image.height as usize, gray, 8)
    } else {
        let sw = usize_key(&sdict, "Width")?;
        let sh = usize_key(&sdict, "Height")?;
        let bits = usize_key(&sdict, "BitsPerComponent").unwrap_or(8);
        (sw, sh, walked, bits)
    };
    if sw == 0 || sh == 0 {
        return None;
    }

    // Nearest-neighbour fit onto the image's own grid.
    let stride = (sw * bits).div_ceil(8);
    let mut plane = vec![255u8; width * height];
    for y in 0..height {
        let sy = y * sh / height;
        for x in 0..width {
            let sx = x * sw / width;
            let bit = sy * stride * 8 + sx * bits;
            plane[y * width + x] = (sample(&samples, bit, bits) * 255.0).round() as u8;
        }
    }
    Some(plane)
}

fn components_of(pdf: &Pdf, colour: Option<&Obj>) -> Option<usize> {
    match colour? {
        Obj::Name(name) => match name.as_str() {
            "DeviceGray" | "CalGray" | "G" => Some(1),
            "DeviceRGB" | "CalRGB" | "RGB" => Some(3),
            "DeviceCMYK" | "CMYK" => Some(4),
            _ => None,
        },
        Obj::Array(items) => match items.first() {
            Some(Obj::Name(name)) => match name.as_str() {
                "Indexed" | "I" => Some(1),
                "ICCBased" => {
                    // The profile stream's `/N` says how many components.
                    if let Some(value) = items.get(1) {
                        if let Obj::Stream(dict, _) = pdf.resolve(value) {
                            if let Some(Obj::Int(value)) = dict.get("N") {
                                return Some(*value as usize);
                            }
                        }
                    }
                    None
                }
                "DeviceGray" | "CalGray" => Some(1),
                "DeviceRGB" | "CalRGB" => Some(3),
                "DeviceCMYK" => Some(4),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// An `/Indexed` palette's colours.
fn indexed_lookup(pdf: &Pdf, items: &[Obj]) -> Option<Vec<[u8; 3]>> {
    let base = items.get(1)?;
    let hival = match items.get(2) {
        Some(Obj::Int(value)) => (*value).max(0) as usize,
        _ => return None,
    };
    let components = components_of(pdf, Some(pdf.resolve(base)))?;
    if components == 0 || components > 4 {
        return None;
    }
    let table = match items.get(3).map(|value| pdf.resolve(value)) {
        Some(Obj::Str(bytes)) => bytes.clone(),
        Some(Obj::Stream(dict, raw)) => stream_data(dict, raw).ok()?,
        _ => return None,
    };
    let mut palette = Vec::with_capacity((hival + 1).min(256));
    for index in 0..=(hival.min(255)) {
        let at = index * components;
        if at + 2 >= table.len() {
            break;
        }
        palette.push([table[at], table[at + 1], table[at + 2]]);
    }
    Some(palette)
}

fn decode_array(dict: &Dict) -> Option<Vec<(f64, f64)>> {
    let Obj::Array(items) = dict.get("Decode")? else {
        return None;
    };
    let mut out = Vec::new();
    for pair in items.chunks(2) {
        if pair.len() != 2 {
            return None;
        }
        let low = match &pair[0] {
            Obj::Int(value) => *value as f64,
            Obj::Real(value) => *value,
            _ => return None,
        };
        let high = match &pair[1] {
            Obj::Int(value) => *value as f64,
            Obj::Real(value) => *value,
            _ => return None,
        };
        out.push((low, high));
    }
    Some(out)
}

fn usize_key(dict: &Dict, key: &str) -> Option<usize> {
    match dict.get(key) {
        Some(Obj::Int(value)) if *value > 0 => Some(*value as usize),
        _ => None,
    }
}

/// Draws `source` onto `canvas` through the affine `matrix`, which maps the
/// unit square onto the canvas — bilinear, the canvas's default smoothing.
fn blit(canvas: &mut Rgb, source: &Rgb, alpha: Option<&[u8]>, matrix: &[f64; 6]) {
    let [a, b, c, d, e, f] = *matrix;
    let det = a * d - b * c;
    if det.abs() < 1e-12 {
        return;
    }
    // The unit square's four corners, in canvas pixels.
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        let x = a * u + c * v + e;
        let y = b * u + d * v + f;
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let x0 = min_x.floor().max(0.0) as i64;
    let y0 = min_y.floor().max(0.0) as i64;
    let x1 = max_x.ceil().min(canvas.width as f64) as i64;
    let y1 = max_y.ceil().min(canvas.height as f64) as i64;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let inv = [
        d / det,
        -b / det,
        -c / det,
        a / det,
        (c * f - d * e) / det,
        (b * e - a * f) / det,
    ];
    for y in y0..y1 {
        for x in x0..x1 {
            let px = x as f64 + 0.5;
            let py = y as f64 + 0.5;
            let u = inv[0] * px + inv[2] * py + inv[4];
            let v = inv[1] * px + inv[3] * py + inv[5];
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            let sx = u * source.width as f64;
            let sy = v * source.height as f64;
            let mut out = bilinear(source, sx, sy);
            if let Some(plane) = alpha {
                let ix = sx.min(source.width as f64 - 1.0) as usize;
                let iy = sy.min(source.height as f64 - 1.0) as usize;
                let opacity = f64::from(
                    plane
                        .get(iy * source.width as usize + ix)
                        .copied()
                        .unwrap_or(255),
                ) / 255.0;
                if opacity <= 0.0 {
                    continue;
                }
                if opacity < 1.0 {
                    // Composite over what the canvas already holds.
                    let under = canvas.pixel(x as u32, y as u32);
                    for channel in 0..3 {
                        out[channel] = ((f64::from(out[channel]) * opacity)
                            + f64::from(under[channel]) * (1.0 - opacity))
                            .round() as u8;
                    }
                }
            }
            canvas.set_pixel(x as u32, y as u32, out);
        }
    }
}

fn bilinear(source: &Rgb, sx: f64, sy: f64) -> [u8; 3] {
    let x0 = sx.floor().max(0.0) as u32;
    let y0 = sy.floor().max(0.0) as u32;
    let x1 = (x0 + 1).min(source.width - 1);
    let y1 = (y0 + 1).min(source.height - 1);
    let fx = (sx - x0 as f64).clamp(0.0, 1.0);
    let fy = (sy - y0 as f64).clamp(0.0, 1.0);
    let mut out = [0.0f64; 3];
    for (dx, wx) in [(x0, 1.0 - fx), (x1, fx)] {
        for (dy, wy) in [(y0, 1.0 - fy), (y1, fy)] {
            let weight = wx * wy;
            let pixel = source.pixel(dx, dy);
            for channel in 0..3 {
                out[channel] += f64::from(pixel[channel]) * weight;
            }
        }
    }
    [
        out[0].round().clamp(0.0, 255.0) as u8,
        out[1].round().clamp(0.0, 255.0) as u8,
        out[2].round().clamp(0.0, 255.0) as u8,
    ]
}

/// Turns an unrotated render into the page's upright view.
fn rotate(image: Rgb, degrees: i32) -> Rgb {
    match degrees {
        90 => {
            // src(x, y) lands at (height - 1 - y, x).
            let mut out = Rgb::white(image.height, image.width);
            for y in 0..image.height {
                for x in 0..image.width {
                    out.set_pixel(image.height - 1 - y, x, image.pixel(x, y));
                }
            }
            out
        }
        180 => {
            let mut out = Rgb::white(image.width, image.height);
            for y in 0..image.height {
                for x in 0..image.width {
                    out.set_pixel(image.width - 1 - x, image.height - 1 - y, image.pixel(x, y));
                }
            }
            out
        }
        270 => {
            // src(x, y) lands at (y, width - 1 - x).
            let mut out = Rgb::white(image.height, image.width);
            for y in 0..image.height {
                for x in 0..image.width {
                    out.set_pixel(y, image.width - 1 - x, image.pixel(x, y));
                }
            }
            out
        }
        _ => image,
    }
}

/// `renderPdfPageToJpeg`: one page as a JPEG data URL, sized like
/// `getViewport({ scale: min(4, IMAGE_LONG_SIDE / long side) })`.
pub(crate) fn render_page_jpeg(pdf: &Pdf, page: &Page) -> Result<String, ResumeError> {
    let [x0, y0, x1, y1] = page.render_view;
    let width = (x1 - x0).max(1.0);
    let height = (y1 - y0).max(1.0);
    let scale = (4.0f64).min(f64::from(IMAGE_LONG_SIDE) / width.max(height));
    let canvas_w = (width * scale).ceil().max(1.0) as u32;
    let canvas_h = (height * scale).ceil().max(1.0) as u32;
    let view = [scale, 0.0, 0.0, scale, -x0 * scale, -y0 * scale];
    let mut painter = Painter {
        canvas: Rgb::white(canvas_w, canvas_h),
        view,
    };
    render_run(pdf, page, &mut painter)?;
    let upright = rotate(painter.canvas, page.rotate);
    let bytes = jpeg::encode(&upright, IMAGE_JPEG_QUALITY)
        .map_err(|()| ResumeError::new(ErrorCode::Corrupt, BAD_PDF, false))?;
    Ok(super::img::jpeg_data_url(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `sample` reader across the bit depths a page carries.
    #[test]
    fn samples_read_at_every_depth() {
        // 8-bit: byte 1 of the stream.
        assert!((sample(&[0, 128, 255], 8, 8) - 128.0 / 255.0).abs() < 1e-9);
        // 16-bit: big-endian, high byte first.
        assert!((sample(&[0x40, 0x00], 0, 16) - 0x4000 as f64 / 65535.0).abs() < 1e-9);
        // 4-bit: high nibble first, then the low one.
        assert!((sample(&[0x3C], 0, 4) - 3.0 / 15.0).abs() < 1e-9);
        assert!((sample(&[0x3C], 4, 4) - 12.0 / 15.0).abs() < 1e-9);
        // 1-bit: any position in the byte, not just the first.
        assert_eq!(sample(&[0b1000_0000], 0, 1), 1.0);
        assert_eq!(sample(&[0b0100_0000], 1, 1), 1.0);
        assert_eq!(sample(&[0b0010_0000], 1, 1), 0.0);
    }

    /// Builds a one-page PDF whose only content is an image XObject.
    fn image_pdf(jpeg: &[u8], page_w: i64, page_h: i64) -> Vec<u8> {
        // The banner sits inside the page with a white margin around it.
        let content = "q\n300 0 0 150 50 25 cm\n/Im0 Do\nQ\n".to_string();
        let _ = (page_w, page_h); // the MediaBox below names the page size
        let mut out = Vec::new();
        let mut offsets = Vec::new();
        let mut push_object = |out: &mut Vec<u8>, body: &str| {
            offsets.push(out.len());
            out.extend_from_slice(body.as_bytes());
        };
        out.extend_from_slice(b"%PDF-1.4\n");
        push_object(
            &mut out,
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        );
        push_object(
            &mut out,
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        );
        push_object(
            &mut out,
            &format!(
                "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w} {page_h}] \
                 /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>\nendobj\n"
            ),
        );
        push_object(
            &mut out,
            &format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
                content.len()
            ),
        );
        let image_object = format!(
            "5 0 obj\n<< /Type /XObject /Subtype /Image /Width 40 /Height 20 \
             /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg.len()
        );
        offsets.push(out.len());
        out.extend_from_slice(image_object.as_bytes());
        out.extend_from_slice(jpeg);
        out.extend_from_slice(b"\nendstream\nendobj\n");
        let xref_at = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
                offsets.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// The full scan path: no text layer, an image page, a JPEG back out.
    #[test]
    fn a_scan_pdf_renders_to_a_jpeg_page() {
        // A red-left / blue-right banner as the page's only content.
        let mut image = super::super::img::Rgb::new(40, 20);
        for y in 0..20 {
            for x in 0..40 {
                let pixel = if x < 20 {
                    [220u8, 30, 30]
                } else {
                    [30, 30, 220]
                };
                image.set_pixel(x, y, pixel);
            }
        }
        let jpeg = super::super::img::jpeg::encode(&image, 95).unwrap();
        let bytes = image_pdf(&jpeg, 400, 200);

        let extracted =
            super::super::entry::extract_resume(&bytes, "scan.pdf", "application/pdf", None)
                .expect("a scan reads as images");
        let super::super::Extracted::Images {
            pages,
            source,
            total_pages,
        } = extracted
        else {
            panic!("expected images");
        };
        assert_eq!(pages.len(), 1);
        assert_eq!(total_pages, 1);
        assert_eq!(source.as_str(), "pdf");

        let payload = pages[0].trim_start_matches("data:image/jpeg;base64,");
        let raw = super::super::img::base64_decode(payload);
        let rendered = jpeg::decode(&raw).expect("page decodes");
        // scale = min(4, 1600 / 400) = 4 → a 1600x800 canvas.
        assert_eq!((rendered.width, rendered.height), (1600, 800));
        // The banner spans the page: left half red, right half blue.
        let left = rendered.pixel(400, 400);
        let right = rendered.pixel(1200, 400);
        assert!(left[0] > 170 && left[2] < 90, "left was {left:?}");
        assert!(right[2] > 170 && right[0] < 90, "right was {right:?}");
        // White margins above and below the banner.
        assert_eq!(rendered.pixel(800, 40), [255, 255, 255]);
    }

    #[test]
    fn rotate_uprights_every_corner() {
        // A 2x1 image, left pixel black: after 90° CW the black sits on top.
        let mut image = Rgb::new(2, 1);
        image.set_pixel(0, 0, [0, 0, 0]);
        image.set_pixel(1, 0, [255, 255, 255]);
        let turned = rotate(image, 90);
        assert_eq!((turned.width, turned.height), (1, 2));
        assert_eq!(turned.pixel(0, 0), [0, 0, 0]);
        assert_eq!(turned.pixel(0, 1), [255, 255, 255]);
        // 270° puts it back the other way up.
        let back = rotate(turned, 270);
        assert_eq!((back.width, back.height), (2, 1));
        assert_eq!(back.pixel(0, 0), [0, 0, 0]);
    }
}
