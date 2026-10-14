//! Thumbnail encoding. Flutter decodes and resizes, since it reads more
//! formats, but can only encode PNG.

use super::*;

/// Lossy, but good enough at thumbnail size.
const WEBP_QUALITY: f32 = 75.0;

/// Lossy WebP from tightly packed RGBA. Keeps alpha.
pub async fn thumbnail_encode_webp(rgba: Vec<u8>, width: u32, height: u32) -> Result<Vec<u8>, ApiError> {
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(err(format!("expected {width}x{height} RGBA, got {} bytes", rgba.len())));
    }
    let webp = webp::Encoder::from_rgba(&rgba, width, height)
        .encode_simple(false, WEBP_QUALITY)
        .map_err(|e| err(format!("WebP encoding failed: {e:?}")))?;
    Ok(webp.to_vec())
}
