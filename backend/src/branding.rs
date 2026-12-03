//! Decode bounded raster uploads and store a canonical PNG without uploaded metadata.

use std::io::Cursor;

use image::{ImageFormat, ImageReader, Limits};

use crate::error::{AppError, AppResult};

pub(crate) const MAX_FAVICON_BYTES: usize = 64 * 1024;
const MIN_SIDE: u32 = 16;
const MAX_SIDE: u32 = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Favicon {
    pub(crate) bytes: Vec<u8>,
    pub(crate) media_type: &'static str,
}

pub(crate) fn validate(declared: &str, data: &[u8]) -> AppResult<Favicon> {
    if data.is_empty() {
        return Err(AppError::invalid(
            "branding.favicon_empty",
            "The favicon file is empty.",
        ));
    }
    if data.len() > MAX_FAVICON_BYTES {
        return Err(AppError::invalid(
            "branding.favicon_too_large",
            "The favicon must be at most 64 KiB.",
        ));
    }
    let format = image::guess_format(data).map_err(|_| invalid_image())?;
    let declared = declared.split(';').next().unwrap_or_default().trim();
    let matches = match format {
        ImageFormat::Png => declared == "image/png",
        ImageFormat::Ico => matches!(declared, "image/x-icon" | "image/vnd.microsoft.icon"),
        _ => return Err(invalid_image()),
    };
    if !matches {
        return Err(AppError::invalid(
            "branding.favicon_type",
            "The image format does not match its declared media type.",
        ));
    }
    let (width, height) = ImageReader::with_format(Cursor::new(data), format)
        .into_dimensions()
        .map_err(|_| invalid_image())?;
    if !(MIN_SIDE..=MAX_SIDE).contains(&width) || !(MIN_SIDE..=MAX_SIDE).contains(&height) {
        return Err(AppError::invalid(
            "branding.favicon_size",
            "The favicon must be between 16 and 512 pixels per side.",
        ));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(4 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|_| invalid_image())?;
    // Re-encode the decoded pixels: never serve ICO entries or ancillary uploaded chunks.
    let mut encoded = Cursor::new(Vec::new());
    decoded
        .write_to(&mut encoded, ImageFormat::Png)
        .map_err(AppError::internal)?;
    let bytes = encoded.into_inner();
    if bytes.len() > MAX_FAVICON_BYTES {
        return Err(AppError::invalid(
            "branding.favicon_too_large",
            "The normalized favicon must be at most 64 KiB.",
        ));
    }
    Ok(Favicon {
        bytes,
        media_type: "image/png",
    })
}

fn invalid_image() -> AppError {
    AppError::invalid(
        "branding.favicon_format",
        "The favicon must be a complete, valid PNG or ICO image.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_bytes(format: ImageFormat, side: u32) -> Vec<u8> {
        let pixels = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            side,
            side,
            image::Rgba([64, 90, 220, 255]),
        ));
        let mut bytes = Cursor::new(Vec::new());
        pixels.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn valid_png_and_ico_become_complete_canonical_pngs() {
        for (format, declared) in [
            (ImageFormat::Png, "image/png"),
            (ImageFormat::Ico, "image/x-icon"),
            (ImageFormat::Ico, "image/vnd.microsoft.icon"),
        ] {
            let file = validate(declared, &image_bytes(format, 32)).unwrap();
            assert_eq!(file.media_type, "image/png");
            let decoded =
                image::load_from_memory_with_format(&file.bytes, ImageFormat::Png).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (32, 32));
        }
    }

    #[test]
    fn rejects_truncated_headers_corrupt_pixels_and_active_content() {
        let png = image_bytes(ImageFormat::Png, 32);
        for data in [
            &png[..24],
            &png[..png.len() / 2],
            b"<svg><script/></svg>".as_slice(),
            b"<html>icon</html>".as_slice(),
        ] {
            assert_eq!(
                validate("image/png", data).unwrap_err().code(),
                "branding.favicon_format"
            );
        }
    }

    #[test]
    fn enforces_dimensions_length_and_declared_type() {
        assert_eq!(
            validate("image/png", &[]).unwrap_err().code(),
            "branding.favicon_empty"
        );
        assert_eq!(
            validate("image/png", &vec![0; MAX_FAVICON_BYTES + 1])
                .unwrap_err()
                .code(),
            "branding.favicon_too_large"
        );
        for side in [8, 1024] {
            assert_eq!(
                validate("image/png", &image_bytes(ImageFormat::Png, side))
                    .unwrap_err()
                    .code(),
                "branding.favicon_size"
            );
        }
        assert_eq!(
            validate("image/x-icon", &image_bytes(ImageFormat::Png, 32))
                .unwrap_err()
                .code(),
            "branding.favicon_type"
        );
    }
}
