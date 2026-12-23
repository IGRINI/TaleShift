use image::DynamicImage;
use rten::{Model, Value};
use std::sync::LazyLock;

const SIDE: usize = 640;
static MODEL: LazyLock<Option<Model>> = LazyLock::new(|| {
    Model::load_static_slice(include_bytes!("face_detection_yunet_2023mar.onnx"))
        .inspect_err(|error| tracing::warn!(%error, "Cannot load YuNet"))
        .ok()
});

#[derive(Clone, Copy, Debug)]
pub(super) struct Face {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub score: f32,
}

impl Face {
    fn overlaps(self, other: Self) -> bool {
        let w = ((self.width + other.width) / 2.0 - (self.x - other.x).abs())
            .clamp(0.0, self.width.min(other.width));
        let h = ((self.height + other.height) / 2.0 - (self.y - other.y).abs())
            .clamp(0.0, self.height.min(other.height));
        let overlap = w * h;
        overlap > 0.3 * (self.width * self.height + other.width * other.height - overlap)
    }
}

pub(super) fn detect(image: &DynamicImage) -> Result<Vec<Face>, Box<dyn std::error::Error>> {
    let model = MODEL.as_ref().ok_or("YuNet unavailable")?;
    let resized = image.thumbnail(SIDE as u32, SIDE as u32).into_rgb8();
    let mut pixels = vec![0.0; 3 * SIDE * SIDE];
    for (x, y, pixel) in resized.enumerate_pixels() {
        for channel in 0..3 {
            pixels[(channel * SIDE + y as usize) * SIDE + x as usize] = pixel[2 - channel] as f32;
        }
    }
    let input = Value::from_shape([1, 3, SIDE, SIDE], pixels)?;
    let mut ids = Vec::new();
    for stride in [8, 16, 32] {
        for name in ["cls", "obj", "bbox"] {
            ids.push(model.node_id(&format!("{name}_{stride}"))?);
        }
    }
    let outputs = model.run(vec![(model.node_id("input")?, input.into())], &ids, None)?;
    let mut values = outputs.into_iter();
    let mut next = || {
        values
            .next()
            .unwrap()
            .into_shape_vec::<f32, 3>()
            .map(|(_, v)| v)
    };
    let mut candidates = Vec::new();
    for stride in [8, 16, 32] {
        let (classes, objects, boxes) = (next()?, next()?, next()?);
        let columns = SIDE / stride;
        let unit = stride as f32;
        for (i, ((class, object), b)) in classes
            .iter()
            .zip(objects)
            .zip(boxes.chunks_exact(4))
            .enumerate()
        {
            let score = (class * object).sqrt();
            if score < 0.8 {
                continue;
            }
            let x = (i % columns) as f32 + b[0];
            let y = (i / columns) as f32 + b[1];
            let sx = unit / resized.width() as f32;
            let sy = unit / resized.height() as f32;
            if (0.0..1.0).contains(&(x * sx)) && (0.0..1.0).contains(&(y * sy)) {
                candidates.push(Face {
                    x: x * sx,
                    y: y * sy,
                    width: b[2].exp() * sx,
                    height: b[3].exp() * sy,
                    score,
                });
            }
        }
    }
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut faces = Vec::new();
    for face in candidates {
        if !faces.iter().any(|other| face.overlaps(*other)) {
            faces.push(face);
        }
    }
    Ok(faces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_detector_runs_on_an_empty_frame() {
        assert!(detect(&DynamicImage::new_rgb8(640, 480))
            .unwrap()
            .is_empty());
    }
}
