use gml_config::{
    comfy::{ComfyTarget, Family},
    SettingsMap,
};
use serde_json::{json, Map, Value};

pub(crate) fn apply_settings(
    data: &mut Map<String, Value>,
    settings: &SettingsMap,
    steps: i64,
    resolution: i64,
) {
    let target = ComfyTarget::from(settings);
    data.insert("family".into(), json!(target.family));
    data.insert("comfy_port".into(), json!(target.port));
    for (field, key) in [
        ("model", "image_model"),
        ("text_encoder", "image_text_encoder"),
        ("vae", "image_vae"),
        ("lora", "image_lora"),
        ("lora_strength", "image_lora_strength"),
        ("lora_trigger", "image_lora_trigger"),
        ("downscale_to_requested", "image_downscale_to_requested"),
    ] {
        if let Some(value) = settings.get(key) {
            data.entry(field).or_insert_with(|| value.clone());
        }
    }
    data.remove("workflow");
    data.remove("auto_prompt");
    match target.family {
        Family::H3 => {
            data.remove("steps");
            if let Some(mp) = settings.get("image_megapixels") {
                data.entry("megapixels").or_insert_with(|| mp.clone());
            }
        }
        Family::Qwen21 => {
            data.remove("megapixels");
            if steps > 0 {
                data.entry("steps").or_insert_with(|| json!(steps));
            }
        }
    }
    let fixed_size = data.get("use_requested_size") == Some(&Value::Bool(true))
        && data.get("preserve_frame") != Some(&Value::Bool(true));
    if resolution <= 0 || fixed_size {
        return;
    }
    let side = |key: &str| data.get(key).and_then(Value::as_i64).filter(|v| *v > 0);
    let (new_width, new_height) = match (side("width"), side("height")) {
        (Some(w), Some(h)) => {
            let longest = w.max(h) as f64;
            let scale = |v: i64| {
                ((v as f64 * resolution as f64 / longest / 16.0).round() as i64 * 16).max(64)
            };
            (scale(w), scale(h))
        }
        _ => (resolution, resolution),
    };
    data.insert("width".into(), json!(new_width));
    data.insert("height".into(), json!(new_height));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_edits_use_the_selected_resolution_and_keep_the_frame() {
        use crate::visuals::references::Picture;
        let mut data = Picture::ScenePortrait.request(true);
        apply_settings(
            data.as_object_mut().unwrap(),
            &SettingsMap::default(),
            0,
            1024,
        );
        assert_eq!(data["width"], 1024);
        assert_eq!(data["height"], 768);
        assert_eq!(data["use_requested_size"], true);
        assert_eq!(data["preserve_frame"], true);
        assert_eq!(data["edit_picture"], true);
        assert_eq!(
            Picture::Location.request(false),
            json!({
                "width":1024, "height":576, "batch":1, "require_references":false, "edit_picture":false
            })
        );
    }

    #[test]
    fn qwen_accepts_steps_and_preserves_the_requested_aspect_ratio() {
        let settings =
            serde_json::from_value(json!({"image_family":"qwen21","image_comfy_port":8193}))
                .unwrap();
        let mut data = json!({"width":768,"height":1152})
            .as_object()
            .unwrap()
            .clone();
        apply_settings(&mut data, &settings, 20, 1024);
        assert_eq!(data["family"], "qwen21");
        assert_eq!(data["comfy_port"], 8193);
        assert_eq!(data["steps"], 20);
        assert_eq!(
            (data["width"].as_u64(), data["height"].as_u64()),
            (Some(688), Some(1024))
        );
        let mut atlas = json!({"steps":8,"width":2048,"height":1184,"use_requested_size":true})
            .as_object()
            .unwrap()
            .clone();
        apply_settings(&mut atlas, &settings, 20, 512);
        assert_eq!(atlas["steps"], 8);
        assert_eq!(atlas["width"], 2048);
        assert_eq!(atlas["height"], 1184);
    }

    #[test]
    fn h3_forwards_components_lora_and_output_settings() {
        let settings = serde_json::from_value(json!({
            "image_family":"h3", "image_comfy_port":8189, "image_model":"p.safetensors",
            "image_text_encoder":"clip.safetensors","image_vae":"vae.safetensors","image_megapixels":16,
            "image_lora":"style.safetensors","image_lora_strength":0.5,"image_lora_trigger":"painterly",
            "image_downscale_to_requested":true,
        })).unwrap();
        let mut data = json!({"workflow":"turbo","auto_prompt":true,"steps":25})
            .as_object()
            .unwrap()
            .clone();
        apply_settings(&mut data, &settings, 25, 0);
        assert_eq!(
            Value::Object(data),
            json!({
                "family":"h3","comfy_port":8189,"model":"p.safetensors","text_encoder":"clip.safetensors",
                "vae":"vae.safetensors","megapixels":16,"lora":"style.safetensors","lora_strength":0.5,
                "lora_trigger":"painterly","downscale_to_requested":true,
            })
        );
    }
}
