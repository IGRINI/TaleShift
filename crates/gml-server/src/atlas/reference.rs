use std::{io::Cursor, ops::Range};

use gml_llm::ImageReference;
use gml_world::atlas::{AtlasHex, AtlasSettings, WorldAtlas};
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder, ImageReader, Rgb, RgbImage};

fn color(hex: &str) -> Rgb<u8> {
    let rgb = u32::from_str_radix(&hex[1..], 16)
        .expect("validated biome RGB")
        .to_be_bytes();
    Rgb([rgb[1], rgb[2], rgb[3]])
}

fn map_bounds(settings: &AtlasSettings) -> (f64, f64) {
    (
        (f64::from(settings.width) + 0.5) * 3.0_f64.sqrt(),
        1.5 * f64::from(settings.height - 1) + 2.0,
    )
}

fn hex_rows(
    hex: AtlasHex,
    bounds: (f64, f64),
    width: u32,
    height: u32,
) -> impl Iterator<Item = (u32, Range<u32>)> {
    let hex_width = 3.0_f64.sqrt();
    let sx = f64::from(width) / bounds.0;
    let sy = f64::from(height) / bounds.1;
    let cx = (f64::from(hex.x) + 0.5 * f64::from(hex.y % 2) + 0.5) * hex_width;
    let cy = 1.5 * f64::from(hex.y) + 1.0;
    let first_pixel = |edge: f64| (edge - 0.5).ceil() as u32;
    (first_pixel((cy - 1.0) * sy)..first_pixel((cy + 1.0) * sy).min(height)).map(move |py| {
        let dy = ((f64::from(py) + 0.5) / sy - cy).abs();
        let half_span = (1.0 - dy).min(0.5) * hex_width;
        let left = first_pixel((cx - half_span) * sx);
        let right = first_pixel((cx + half_span) * sx).min(width);
        (py, left..right)
    })
}

fn encode_png(
    pixels: &[u8],
    width: u32,
    height: u32,
    color_type: ExtendedColorType,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(pixels, width, height, color_type)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

pub(super) fn reference(atlas: &WorldAtlas) -> Result<(ImageReference, u32, u32), String> {
    atlas.validate()?;
    let bounds = map_bounds(&atlas.settings);
    let scale = 1024.0 / bounds.0.max(bounds.1);
    let width = (bounds.0 * scale).round() as u32;
    let height = (bounds.1 * scale).round() as u32;
    let palette: std::collections::BTreeMap<_, _> = atlas
        .biomes
        .iter()
        .map(|b| (b.id.as_str(), color(&b.color)))
        .collect();
    let background = color(
        &atlas
            .biomes
            .iter()
            .find(|b| !b.terrain.is_land())
            .expect("validated water biome")
            .color,
    );
    let mut image = RgbImage::from_pixel(width, height, background);
    for tile in &atlas.tiles {
        let tile_color = palette[tile.biome_id()];
        if tile_color == background {
            continue;
        }
        for (py, row) in hex_rows(tile.hex(), bounds, width, height) {
            for px in row {
                image.put_pixel(px, py, tile_color);
            }
        }
    }
    let bytes = encode_png(image.as_raw(), width, height, ExtendedColorType::Rgb8)?;
    Ok((
        ImageReference {
            bytes,
            media_type: "image/png".into(),
        },
        width,
        height,
    ))
}

pub(super) fn masked_art(
    bytes: &[u8],
    settings: &AtlasSettings,
    visible: &[AtlasHex],
) -> Result<Vec<u8>, String> {
    settings.validate()?;
    if visible.len() > usize::from(settings.width) * usize::from(settings.height)
        || visible
            .iter()
            .any(|hex| hex.x >= settings.width || hex.y >= settings.height)
    {
        return Err("invalid visible atlas cells".into());
    }
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("atlas illustration exceeds 64 MiB".into());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|error| error.to_string())?
        .into_rgba8();
    let (width, height) = image.dimensions();
    let mut out = vec![0; image.as_raw().len()];
    let bounds = map_bounds(settings);
    for &hex in visible {
        for (y, row) in hex_rows(hex, bounds, width, height) {
            let start = ((y * width + row.start) * 4) as usize;
            let end = ((y * width + row.end) * 4) as usize;
            out[start..end].copy_from_slice(&image.as_raw()[start..end]);
        }
    }
    encode_png(&out, width, height, ExtendedColorType::Rgba8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_places_each_biome_under_its_interactive_hex() {
        let atlas = WorldAtlas::generate(541, AtlasSettings::default()).unwrap();
        let (reference, width, height) = reference(&atlas).unwrap();
        assert_eq!(reference.media_type, "image/png");
        let decoded = image::load_from_memory(&reference.bytes).unwrap().to_rgb8();
        assert_eq!(decoded.dimensions(), (width, height));
        let cols = f64::from(atlas.settings.width) + 0.5;
        let rows = f64::from(atlas.settings.height - 1) * 1.5 + 2.0;
        let expected_height = f64::from(width) * rows / (cols * 3.0_f64.sqrt());
        assert!((f64::from(height) - expected_height).abs() <= 0.5);
        for tile in &atlas.tiles {
            let x = (f64::from(tile.x) + 0.5 + 0.5 * f64::from(tile.y % 2)) / cols;
            let y = (f64::from(tile.y) * 1.5 + 1.0) / rows;
            assert_eq!(
                decoded.get_pixel(
                    (x * f64::from(width)) as u32,
                    (y * f64::from(height)) as u32
                ),
                &color(
                    &atlas
                        .biomes
                        .iter()
                        .find(|b| b.id == tile.biome_id())
                        .unwrap()
                        .color
                )
            );
        }
    }

    #[test]
    fn reference_does_not_encode_site_positions_or_names() {
        let mut atlas = WorldAtlas::generate(6, AtlasSettings::default()).unwrap();
        let (before, _, _) = reference(&atlas).unwrap();
        atlas.sites.truncate(1);
        atlas.sites[0].name = "Changed".into();
        let hex = atlas.start_hex();
        atlas.sites[0].x = hex.x;
        atlas.sites[0].y = hex.y;
        let (after, _, _) = reference(&atlas).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn fogged_illustration_removes_color_and_alpha_outside_visible_hexes() {
        let settings = AtlasSettings {
            width: 16,
            height: 12,
            ..Default::default()
        };
        let (width, height) = (528, 370);
        let original = RgbImage::from_fn(width, height, |x, y| Rgb([x as u8, y as u8, 173]));
        let bytes = encode_png(original.as_raw(), width, height, ExtendedColorType::Rgb8).unwrap();
        let visible = [AtlasHex { x: 2, y: 1 }, AtlasHex { x: 9, y: 4 }];
        let masked = masked_art(&bytes, &settings, &visible).unwrap();
        let result = image::load_from_memory(&masked).unwrap().to_rgba8();
        assert_eq!(result.dimensions(), (width, height));
        let mut visible_pixels = 0;
        for (x, y, pixel) in result.enumerate_pixels() {
            let px = (f64::from(x) + 0.5) / f64::from(width) * 16.5;
            let py = (f64::from(y) + 0.5) / f64::from(height) * 18.5;
            let inside = visible.iter().any(|hex| {
                let cx = f64::from(hex.x) + 0.5 + 0.5 * f64::from(hex.y % 2);
                let cy = f64::from(hex.y) * 1.5 + 1.0;
                let (dx, dy) = ((px - cx).abs(), (py - cy).abs());
                dx <= 0.5 && dx + dy <= 1.0
            });
            if inside {
                assert_eq!(pixel.0, [x as u8, y as u8, 173, 255]);
                visible_pixels += 1;
            } else {
                assert_eq!(pixel.0, [0; 4]);
            }
        }
        assert!(visible_pixels > 1000);
    }

    #[test]
    fn fogged_illustration_rejects_images_above_decoder_limits() {
        let image = RgbImage::new(4097, 1);
        let bytes = encode_png(image.as_raw(), 4097, 1, ExtendedColorType::Rgb8).unwrap();
        assert!(masked_art(&bytes, &AtlasSettings::default(), &[]).is_err());
    }
}
