//! Thumbnail encoding, ThumbHash previews, and the encrypted thumbnail cache.
//! Flutter decodes and resizes, since it reads more formats, but can only
//! encode PNG.

use super::*;

/// Lossy, but good enough at thumbnail size.
const WEBP_QUALITY: f32 = 75.0;

/// ThumbHash only keeps this much detail, so a larger input is wasted work.
const THUMBHASH_MAX_DIMENSION: u32 = 100;

fn check_rgba(rgba: &[u8], width: u32, height: u32) -> Result<(), ApiError> {
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(err(format!("expected {width}x{height} RGBA, got {} bytes", rgba.len())));
    }
    Ok(())
}

/// Lossy WebP from tightly packed RGBA. Keeps alpha.
pub async fn thumbnail_encode_webp(rgba: Vec<u8>, width: u32, height: u32) -> Result<Vec<u8>, ApiError> {
    check_rgba(&rgba, width, height)?;
    let webp = webp::Encoder::from_rgba(&rgba, width, height)
        .encode_simple(false, WEBP_QUALITY)
        .map_err(|e| err(format!("WebP encoding failed: {e:?}")))?;
    Ok(webp.to_vec())
}

/// ThumbHash of tightly packed RGBA, at most 100x100.
pub async fn thumbhash_encode(rgba: Vec<u8>, width: u32, height: u32) -> Result<Vec<u8>, ApiError> {
    check_rgba(&rgba, width, height)?;
    if width == 0 || height == 0 || width > THUMBHASH_MAX_DIMENSION || height > THUMBHASH_MAX_DIMENSION {
        return Err(err(format!(
            "ThumbHash input must be 1-{THUMBHASH_MAX_DIMENSION}px per side, got {width}x{height}"
        )));
    }
    Ok(thumbhash::rgba_to_thumb_hash(width as usize, height as usize, &rgba))
}

/// Renders a ThumbHash as a small lossless WebP, for `Image.memory`.
pub async fn thumbhash_to_image(hash: Vec<u8>) -> Result<Vec<u8>, ApiError> {
    let (width, height, rgba) = thumbhash::thumb_hash_to_rgba(&hash).map_err(|_| err("not a valid ThumbHash"))?;
    let webp = webp::Encoder::from_rgba(&rgba, width as u32, height as u32).encode_lossless();
    Ok(webp.to_vec())
}

impl StashHandle {
    /// Keyed by attachment blob id.
    pub async fn thumbnail_get(&self, blob_id: Vec<u8>) -> Result<Option<Vec<u8>>, ApiError> {
        self.thumbnails.get(&to_blob_id(blob_id)?).map_err(err)
    }

    pub async fn thumbnail_put(&self, blob_id: Vec<u8>, thumbnail: Vec<u8>) -> Result<(), ApiError> {
        self.thumbnails.put(&to_blob_id(blob_id)?, &thumbnail).map_err(err)
    }

    pub async fn thumbnail_delete(&self, blob_id: Vec<u8>) -> Result<(), ApiError> {
        self.thumbnails.delete(&to_blob_id(blob_id)?).map_err(err)
    }
}
