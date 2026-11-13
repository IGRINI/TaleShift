//! The application's own pictures, read back to serve as reference images.

use super::super::{
    character_asset_segments, fetch_generated_image_bytes, image_extension_from_bytes,
    sidecar_image_path, AppState,
};

fn media_type(bytes: &[u8]) -> Option<&'static str> {
    Some(match image_extension_from_bytes(bytes)? {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// The bytes of a stored picture, or `None` when it cannot be read, so the
/// caller draws from the description alone.
pub(crate) async fn reference_image(
    state: &AppState,
    url: &str,
) -> Option<gml_llm::ImageReference> {
    let bytes = if let Some(path) = sidecar_image_path(url) {
        fetch_generated_image_bytes(state, &path).await.ok()?
    } else if let Some((character_id, filename)) = character_asset_segments(url) {
        let store = state.character_store.clone();
        let (character_id, filename) = (character_id.to_string(), filename.to_string());
        tokio::task::spawn_blocking(move || {
            store
                .lock()
                .expect("character store lock poisoned")
                .read_asset(&character_id, &filename)
        })
        .await
        .ok()?
        .ok()??
    } else {
        return None;
    };
    let media_type = media_type(&bytes)?.to_string();
    Some(gml_llm::ImageReference { bytes, media_type })
}
