use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    ops::Range,
};

use gml_llm::ImageReference;
use gml_world::atlas::{AtlasHex, AtlasSettings, RiverSegment, WorldAtlas};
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

fn hex_center(hex: AtlasHex) -> (f64, f64) {
    let col = f64::from(hex.x) + 0.5 * f64::from(hex.y % 2) + 0.5;
    (col * 3.0_f64.sqrt(), 1.5 * f64::from(hex.y) + 1.0)
}

fn blend(base: Rgb<u8>, ink: Rgb<u8>, opacity: f64) -> Rgb<u8> {
    Rgb(std::array::from_fn(|i| {
        let channel = f64::from(base[i]);
        (channel + (f64::from(ink[i]) - channel) * opacity).round() as u8
    }))
}

fn stroke_line(
    image: &mut RgbImage,
    start: (f64, f64),
    end: (f64, f64),
    radius: f64,
    ink: Rgb<u8>,
) {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let length_squared = dx * dx + dy * dy;
    let margin = radius + 1.0;
    let left = (start.0.min(end.0) - margin).floor() as u32;
    let top = (start.1.min(end.1) - margin).floor() as u32;
    let right = ((start.0.max(end.0) + margin).ceil() as u32).min(image.width());
    let bottom = ((start.1.max(end.1) + margin).ceil() as u32).min(image.height());
    for y in top..bottom {
        for x in left..right {
            let px = f64::from(x) + 0.5 - start.0;
            let py = f64::from(y) + 0.5 - start.1;
            let t = ((px * dx + py * dy) / length_squared).clamp(0.0, 1.0);
            let distance = (px - t * dx).hypot(py - t * dy);
            let opacity = (radius + 0.5 - distance).clamp(0.0, 1.0);
            if opacity > 0.0 {
                let pixel = image.get_pixel_mut(x, y);
                *pixel = blend(*pixel, ink, opacity);
            }
        }
    }
}

fn below_confluences(segments: &[RiverSegment]) -> BTreeSet<AtlasHex> {
    let mut downstream = BTreeMap::new();
    let mut received = BTreeSet::new();
    let mut confluences = Vec::new();
    for edge in segments {
        downstream.insert(edge.from, edge.to);
        if !received.insert(edge.to) {
            confluences.push(edge.to);
        }
    }
    let mut wide = BTreeSet::new();
    for mut cell in confluences {
        while let Some(&next) = downstream.get(&cell) {
            if !wide.insert(cell) {
                break;
            }
            cell = next;
        }
    }
    wide
}

fn river_point(edge: &RiverSegment, t: f64) -> (f64, f64) {
    let (a, b) = (edge.from, edge.to);
    let direction = if (a.x + a.y + 2 * b.x + 3 * b.y) % 2 == 0 {
        -1.0
    } else {
        1.0
    };
    let bend = direction * (0.18 + 0.035 * f64::from((3 * a.x + 7 * a.y + b.x + b.y) % 4));
    let (ax, ay) = hex_center(a);
    let (bx, by) = hex_center(b);
    let (dx, dy) = (bx - ax, by - ay);
    let offset = 2.0 * t * (1.0 - t) * bend;
    (ax + dx * t - dy * offset, ay + dy * t + dx * offset)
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
    let (cx, cy) = hex_center(hex);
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
    let scale = 2048.0 / bounds.0.max(bounds.1);
    let latent_aligned = |side: f64| (side * scale / 16.0).round() as u32 * 16;
    let width = latent_aligned(bounds.0);
    let height = latent_aligned(bounds.1);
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
    let paper = Rgb([255; 3]);
    for tile in &atlas.tiles {
        let mut tile_color = palette[tile.biome_id()];
        if atlas.geography.is_lake(tile.hex()) {
            tile_color = blend(tile_color, paper, 0.18);
        }
        if tile_color == background {
            continue;
        }
        for (py, row) in hex_rows(tile.hex(), bounds, width, height) {
            for px in row {
                image.put_pixel(px, py, tile_color);
            }
        }
    }
    let water = atlas.river_color().map_or(background, color);
    let ink = blend(water, paper, 0.30);
    let to_pixel = |(x, y)| {
        (
            x / bounds.0 * f64::from(width),
            y / bounds.1 * f64::from(height),
        )
    };
    let wide = below_confluences(&atlas.geography.rivers);
    for segment in &atlas.geography.rivers {
        let half_width = if wide.contains(&segment.from) {
            0.1225
        } else {
            0.0575
        };
        let radius = (scale * half_width).max(0.72);
        let mut start = to_pixel(hex_center(segment.from));
        for step in 1..=8 {
            let end = to_pixel(river_point(segment, f64::from(step) / 8.0));
            stroke_line(&mut image, start, end, radius, ink);
            start = end;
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
    use gml_world::atlas::Biome;

    #[test]
    fn reference_aligns_biomes_lakes_and_river_courses_with_interactive_hexes() {
        let mut palette = gml_world::atlas::default_biomes();
        palette
            .iter_mut()
            .find(|b| b.terrain == Biome::Coast)
            .unwrap()
            .color = "#76348A".into();
        let settings = AtlasSettings {
            river_density: 3,
            lake_density: 3,
            island_density: 3,
            ..Default::default()
        };
        let atlas = WorldAtlas::generate_with_biomes(541, settings, palette).unwrap();
        let (raster, width, height) = reference(&atlas).unwrap();
        assert_eq!(raster.media_type, "image/png");
        let decoded = image::load_from_memory(&raster.bytes).unwrap().to_rgb8();
        assert_eq!(decoded.dimensions(), (width, height));
        assert_eq!(width.max(height), 2048);
        assert_eq!((width % 16, height % 16), (0, 0));
        let cols = f64::from(atlas.settings.width) + 0.5;
        let rows = f64::from(atlas.settings.height - 1) * 1.5 + 2.0;
        let expected_height = f64::from(width) * rows / (cols * 3.0_f64.sqrt());
        assert!((f64::from(height) - expected_height).abs() <= 8.0);
        let ink = blend(color("#76348A"), Rgb([255; 3]), 0.30);
        let mut dry = atlas.clone();
        dry.geography.rivers.clear();
        let ground = image::load_from_memory(&reference(&dry).unwrap().0.bytes)
            .unwrap()
            .to_rgb8();
        let check_stroke = |px, py| {
            let difference = |pixel: &Rgb<u8>| {
                (0..3)
                    .map(|i| u16::from(pixel[i].abs_diff(ink[i])))
                    .sum::<u16>()
            };
            let base = difference(ground.get_pixel(px, py));
            let actual = difference(decoded.get_pixel(px, py));
            assert!(actual <= base / 2 + 3, "missing river at ({px},{py})");
        };
        assert!(!atlas.geography.rivers.is_empty());
        assert!(!atlas.geography.lakes.is_empty());
        let mut river_cells = std::collections::BTreeSet::new();
        for segment in &atlas.geography.rivers {
            river_cells.extend([segment.from, segment.to]);
            let (x, y) = river_point(segment, 0.5);
            let px = x / (cols * 3.0_f64.sqrt()) * f64::from(width);
            let py = y / rows * f64::from(height);
            check_stroke(px as u32, py as u32);
        }
        for tile in &atlas.tiles {
            let x = (f64::from(tile.x) + 0.5 + 0.5 * f64::from(tile.y % 2)) / cols;
            let y = (f64::from(tile.y) * 1.5 + 1.0) / rows;
            let base = color(&atlas.biome_at(tile.hex()).unwrap().color);
            let px = (x * f64::from(width)) as u32;
            let py = (y * f64::from(height)) as u32;
            if river_cells.contains(&tile.hex()) {
                check_stroke(px, py);
                continue;
            }
            let expected = if atlas.geography.is_lake(tile.hex()) {
                blend(base, Rgb([255; 3]), 0.18)
            } else {
                base
            };
            assert_eq!(decoded.get_pixel(px, py), &expected);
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
