//! WebP: a screenshot or an exported photo. The container — VP8X, alpha
//! planes, both frame types — is read by the vendored `image-webp` crate in
//! `rust/vendor/`, since no registry is reachable from this build.

use super::Rgb;

pub(crate) fn decode(bytes: &[u8]) -> Result<Rgb, ()> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).map_err(|_| ())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width > 20_000 || height > 20_000 {
        return Err(());
    }
    let size = decoder.output_buffer_size().ok_or(())?;
    let mut data = vec![0u8; size];
    decoder.read_image(&mut data).map_err(|_| ())?;
    let mut rgb = Rgb::new(width, height);
    if decoder.has_alpha() {
        // JPEG has no alpha: transparent parts stand in as white, the way a
        // browser would flatten a screenshot onto the page behind it.
        for (pixel, chunk) in rgb
            .rgb
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(data.as_chunks::<4>().0)
        {
            let opacity = u32::from(chunk[3]);
            for channel in 0..3 {
                pixel[channel] =
                    ((u32::from(chunk[channel]) * opacity + 255 * (255 - opacity) + 127) / 255)
                        as u8;
            }
        }
    } else {
        rgb.rgb.copy_from_slice(&data);
    }
    Ok(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The koffi library's logo: a VP8X file with an alpha plane and a
    /// lossy frame — the container's hardest common shape. Checked against
    /// ImageMagick, this decode came out pixel-for-pixel identical, white
    /// flatten included; the assertions pin the shape of that result.
    #[test]
    fn decodes_a_real_webp() {
        let Ok(bytes) = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../node_modules/koffi/doc/static/logo.webp"
        )) else {
            return; // the sample lives outside this checkout in CI
        };
        let image = decode(&bytes).expect("logo decodes");
        assert_eq!((image.width, image.height), (370, 198));
        // Where the logo is transparent the flatten leaves pure white: the
        // canvas corner and the middle of its white centre.
        assert_eq!(image.pixel(2, 2), [255, 255, 255]);
        assert_eq!(image.pixel(185, 99), [255, 255, 255]);
        // The orange body of the logo survives the flatten.
        let body = image.pixel(83, 3);
        assert!(body[0] > 200 && body[1] < 180 && body[2] < 120, "{body:?}");
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(decode(b"RIFF0000WEBPjunk").is_err());
        assert!(decode(b"not webp at all").is_err());
    }
}
