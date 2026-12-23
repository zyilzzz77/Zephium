//! Copied pictures: decoded within bounds, stored as PNG with a thumbnail,
//! and written back as the two forms programs and pages take.
//!
//! Only pixels are kept. Encoding them again drops whatever else the original
//! carried, such as where a photo was taken.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use sha2::{Digest, Sha256};

use super::source::Skip;

/// Most bytes a decoded picture may take, four to a pixel.
pub(super) const MAX_DECODED_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_PNG_BYTES: usize = zephium_store::clipboard::MAX_CLIPBOARD_IMAGE_BYTES;
const THUMBNAIL_SIDE: u32 = 320;
const FILE_HEADER: usize = 14;

pub(super) struct Picture {
    /// Over the size and the pixels, so the same picture copied as another
    /// format is the same entry.
    pub digest: [u8; 32],
    pub png: Vec<u8>,
    pub thumbnail: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// The formats a copied file may have. Never SVG: it is a document.
pub(super) fn is_picture_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg", "webp", "bmp", "gif"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn within(width: u32, height: u32) -> Result<(), Skip> {
    if width == 0 || height == 0 {
        return Err(Skip::Malformed);
    }
    if u64::from(width) * u64::from(height) * 4 > MAX_DECODED_BYTES {
        return Err(Skip::TooLarge);
    }
    Ok(())
}

fn decode_with<'a>(mut decoder: impl ImageDecoder + 'a) -> Result<DynamicImage, Skip> {
    let (width, height) = decoder.dimensions();
    within(width, height)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES * 2);
    decoder.set_limits(limits).map_err(|_| Skip::TooLarge)?;
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|_| Skip::Malformed)?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    Ok(picture)
}

/// A whole picture file: a copied PNG, or a file from disk.
pub(super) fn decode_file(bytes: &[u8]) -> Result<DynamicImage, Skip> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Skip::Malformed)?;
    if !matches!(
        reader.format(),
        Some(
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::WebP
                | ImageFormat::Bmp
                | ImageFormat::Gif
        )
    ) {
        return Err(Skip::Unsupported);
    }
    decode_with(reader.into_decoder().map_err(|_| Skip::Malformed)?)
}

/// A device-independent bitmap: a BMP file without its file header.
pub(super) fn decode_dib(bytes: &[u8]) -> Result<DynamicImage, Skip> {
    let decoder = image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(bytes))
        .map_err(|_| Skip::Malformed)?;
    let picture = decode_with(decoder)?;
    // Many programs leave the fourth byte of an opaque bitmap at zero.
    if picture.color().has_alpha() {
        let mut pixels = picture.into_rgba8();
        if pixels.pixels().all(|pixel| pixel.0[3] == 0) {
            for pixel in pixels.pixels_mut() {
                pixel.0[3] = 255;
            }
        }
        return Ok(pixels.into());
    }
    Ok(picture)
}

fn png(picture: &DynamicImage) -> Result<Vec<u8>, Skip> {
    let mut bytes = Vec::new();
    picture
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .map_err(|_| Skip::Malformed)?;
    Ok(bytes)
}

pub(super) fn prepare(picture: DynamicImage) -> Result<Picture, Skip> {
    let pixels = picture.into_rgba8();
    let (width, height) = pixels.dimensions();
    within(width, height)?;
    let mut hash = Sha256::new();
    hash.update(b"image\0");
    hash.update(width.to_le_bytes());
    hash.update(height.to_le_bytes());
    hash.update(pixels.as_raw());
    let opaque = pixels.pixels().all(|pixel| pixel.0[3] == 255);
    let mut picture = DynamicImage::from(pixels);
    if opaque {
        picture = picture.into_rgb8().into();
    }
    let encoded = png(&picture)?;
    if encoded.len() > MAX_PNG_BYTES {
        return Err(Skip::TooLarge);
    }
    let thumbnail = if width > THUMBNAIL_SIDE || height > THUMBNAIL_SIDE {
        png(&picture.thumbnail(THUMBNAIL_SIDE, THUMBNAIL_SIDE))?
    } else {
        encoded.clone()
    };
    Ok(Picture {
        digest: hash.finalize().into(),
        png: encoded,
        thumbnail,
        width,
        height,
    })
}

/// The bitmap form of a stored PNG. It has no transparency, so what is behind
/// a transparent picture is white, as on paper.
pub(super) fn dib_of(png: &[u8]) -> Option<Vec<u8>> {
    let mut pixels = decode_file(png).ok()?.into_rgba8();
    for pixel in pixels.pixels_mut() {
        let alpha = u32::from(pixel.0[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
    }
    let mut file = Vec::new();
    DynamicImage::from(pixels)
        .into_rgb8()
        .write_to(&mut Cursor::new(&mut file), ImageFormat::Bmp)
        .ok()?;
    file.get(FILE_HEADER..).map(<[u8]>::to_vec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn sample(alpha: u8) -> RgbaImage {
        RgbaImage::from_fn(5, 3, |x, y| Rgba([x as u8 * 40, y as u8 * 80, 200, alpha]))
    }

    fn encoded(picture: &RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Vec::new();
        DynamicImage::from(picture.clone())
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        bytes
    }

    /// A 32-bit bitmap as programs put it on the clipboard: bottom row first.
    fn dib(picture: &RgbaImage, alpha: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        for field in [
            40_u32,
            picture.width(),
            picture.height(),
            1 | 32 << 16,
            0,
            0,
            0,
            0,
            0,
            0,
        ] {
            bytes.extend(field.to_le_bytes());
        }
        for row in picture.rows().rev() {
            for pixel in row {
                let [r, g, b, _] = pixel.0;
                bytes.extend([b, g, r, alpha]);
            }
        }
        bytes
    }

    #[test]
    fn the_same_picture_is_one_entry_in_every_format() {
        let picture = sample(255);
        let from_png = prepare(decode_file(&encoded(&picture, ImageFormat::Png)).unwrap()).unwrap();
        // The unused fourth byte is zero in some programs and not in others.
        for alpha in [0, 255] {
            let from_dib = prepare(decode_dib(&dib(&picture, alpha)).unwrap()).unwrap();
            assert_eq!(from_dib.digest, from_png.digest);
        }
        assert_eq!((from_png.width, from_png.height), (5, 3));
        assert_eq!(
            decode_file(&from_png.png).unwrap().into_rgba8(),
            picture,
            "stored without loss"
        );
        let other = prepare(sample(128).into()).unwrap();
        assert_ne!(other.digest, from_png.digest);
    }

    #[test]
    fn a_written_back_bitmap_reads_as_the_same_picture() {
        let stored = prepare(sample(255).into()).unwrap();
        let bitmap = dib_of(&stored.png).unwrap();
        assert_eq!(
            prepare(decode_dib(&bitmap).unwrap()).unwrap().digest,
            stored.digest
        );
        // Transparency falls on white.
        let clear = prepare(RgbaImage::from_pixel(2, 2, Rgba([0, 0, 0, 0])).into()).unwrap();
        let bitmap = decode_dib(&dib_of(&clear.png).unwrap())
            .unwrap()
            .into_rgba8();
        assert!(bitmap.pixels().all(|pixel| pixel.0 == [255; 4]));
    }

    #[test]
    fn thumbnails_fit_their_side_and_keep_the_shape() {
        let wide = prepare(DynamicImage::new_rgb8(1920, 1080)).unwrap();
        let thumbnail = decode_file(&wide.thumbnail).unwrap();
        assert_eq!((thumbnail.width(), thumbnail.height()), (320, 180));
        let small = prepare(sample(255).into()).unwrap();
        assert_eq!(small.thumbnail, small.png);
    }

    #[test]
    fn a_picture_past_the_limit_is_refused_by_its_header() {
        // 4,097 x 4,096 pixels is just over 64 MB, and no pixel follows.
        let mut header = dib(&sample(255), 255);
        header.truncate(40);
        header[4..8].copy_from_slice(&4_097_u32.to_le_bytes());
        header[8..12].copy_from_slice(&4_096_u32.to_le_bytes());
        assert_eq!(decode_dib(&header).err(), Some(Skip::TooLarge));
        assert!(within(4_096, 4_096).is_ok());
        assert!(within(3_840, 2_160).is_ok(), "a 4K screenshot fits");
    }

    #[test]
    fn documents_and_broken_pictures_are_refused() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script/></svg>"#;
        assert_eq!(decode_file(svg).err(), Some(Skip::Unsupported));
        assert!(!is_picture_file(std::path::Path::new("a.svg")));
        assert!(is_picture_file(std::path::Path::new("C:\\x\\Photo.JPG")));
        assert!(!is_picture_file(std::path::Path::new("notes")));
        let mut broken = encoded(&sample(255), ImageFormat::Png);
        broken.truncate(40);
        assert_eq!(decode_file(&broken).err(), Some(Skip::Malformed));
        assert_eq!(decode_dib(&[1, 2, 3]).err(), Some(Skip::Malformed));
        assert_eq!(decode_dib(&[]).err(), Some(Skip::Malformed));
    }
}
