use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    ops::Range,
};

use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
};
use gml_llm::ImageReference;
use gml_persistence::StoreError;
use gml_world::atlas::{AtlasHex, AtlasPathBends, AtlasSettings, RiverSegment, WorldAtlas};
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder, ImageReader, Rgb, RgbImage};

mod labels;
mod marks;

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

#[derive(Clone, Copy)]
struct Projection {
    sx: f64,
    sy: f64,
}

impl Projection {
    fn new(bounds: (f64, f64), width: u32, height: u32) -> Self {
        Self {
            sx: f64::from(width) / bounds.0,
            sy: f64::from(height) / bounds.1,
        }
    }

    fn pixel(self, (x, y): (f64, f64)) -> (f64, f64) {
        (x * self.sx, y * self.sy)
    }

    fn scale(self) -> f64 {
        self.sx.min(self.sy)
    }
}

pub(super) fn percent_position(settings: &AtlasSettings, hex: AtlasHex) -> [f64; 2] {
    let (x, y) = Projection::new(map_bounds(settings), 1000, 1000).pixel(hex.center());
    [x.round() / 10.0, y.round() / 10.0]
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
            let t = ((px * dx + py * dy) / length_squared.max(f64::EPSILON)).clamp(0.0, 1.0);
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

fn stroke_curve(
    image: &mut RgbImage,
    projection: Projection,
    point: impl Fn(f64) -> (f64, f64),
    radius: f64,
    ink: Rgb<u8>,
) {
    let mut start = projection.pixel(point(0.0));
    for step in 1..=12 {
        let end = projection.pixel(point(f64::from(step) / 12.0));
        stroke_line(image, start, end, radius, ink);
        start = end;
    }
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
    let (cx, cy) = hex.center();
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

fn terrain(atlas: &WorldAtlas, width: u32, height: u32, bends: &AtlasPathBends) -> RgbImage {
    let bounds = map_bounds(&atlas.settings);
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
    let projection = Projection::new(bounds, width, height);
    let wide = below_confluences(&atlas.geography.rivers);
    let radius = |hex: AtlasHex| {
        let half_width = if wide.contains(&hex) { 0.1225 } else { 0.0575 };
        (projection.scale() * half_width).max(0.72)
    };
    for segment in &atlas.geography.rivers {
        let (start, end) = bends.river_span(*segment);
        stroke_curve(
            &mut image,
            projection,
            |t| segment.point(start + (end - start) * t),
            radius(segment.from),
            ink,
        );
    }
    for bend in &bends.rivers {
        stroke_curve(
            &mut image,
            projection,
            |t| bend.point(t),
            radius(bend.hex),
            ink,
        );
    }
    image
}

pub(super) fn reference(atlas: &WorldAtlas) -> Result<(ImageReference, u32, u32), String> {
    atlas.validate()?;
    let bounds = map_bounds(&atlas.settings);
    let scale = 2048.0 / bounds.0.max(bounds.1);
    let latent_aligned = |side: f64| (side * scale / 16.0).round() as u32 * 16;
    let width = latent_aligned(bounds.0);
    let height = latent_aligned(bounds.1);
    let bends = atlas.geography.path_bends();
    let mut image = terrain(atlas, width, height, &bends);
    let projection = Projection::new(bounds, width, height);
    marks::draw_routes(&mut image, atlas, projection, &bends);
    marks::draw_sites(&mut image, atlas, projection);
    labels::draw(&mut image, atlas, projection);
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

pub(super) use marks::faction_color;

pub(super) async fn studio(
    State(state): State<crate::AppState>,
    Path(id): Path<String>,
) -> Result<Response, Response> {
    let bytes = super::stored(&state, move |store| {
        let map = store.world_atlas(&id)?.map;
        reference(&map)
            .map(|(image, _, _)| image.bytes)
            .map_err(StoreError::Payload)
    })
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        bytes,
    )
        .into_response())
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
        let png = image::load_from_memory(&raster.bytes).unwrap().to_rgb8();
        assert_eq!(png.dimensions(), (width, height));
        let bends = atlas.geography.path_bends();
        let decoded = terrain(&atlas, width, height, &bends);
        assert_eq!(width.max(height), 2048);
        assert_eq!((width % 16, height % 16), (0, 0));
        let cols = f64::from(atlas.settings.width) + 0.5;
        let rows = f64::from(atlas.settings.height - 1) * 1.5 + 2.0;
        let expected_height = f64::from(width) * rows / (cols * 3.0_f64.sqrt());
        assert!((f64::from(height) - expected_height).abs() <= 8.0);
        let ink = blend(color("#76348A"), Rgb([255; 3]), 0.30);
        let mut dry = atlas.clone();
        dry.geography.rivers.clear();
        let ground = terrain(&dry, width, height, &dry.geography.path_bends());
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
            let (x, y) = segment.point(0.5);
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
                if let Some(bend) = bends.rivers.iter().find(|b| b.hex == tile.hex()) {
                    let (x, y) = Projection::new(map_bounds(&atlas.settings), width, height)
                        .pixel(bend.point(0.5));
                    check_stroke(x as u32, y as u32);
                } else {
                    check_stroke(px, py);
                }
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
    fn city_reference_anchors_the_faction_symbol_and_cyrillic_name_to_its_hex() {
        let mut map = WorldAtlas::generate(
            6,
            AtlasSettings {
                site_density: 1,
                ..Default::default()
            },
        )
        .unwrap();
        let city = map
            .sites
            .iter()
            .position(|s| s.kind == gml_world::atlas::SiteKind::City)
            .unwrap();
        let hex = map.sites[city].hex();
        map.sites[city].faction_id = Some(map.factions[0].id.clone());
        map.sites[city].name = "Ёлки".into();
        let (first, w, h) = reference(&map).unwrap();
        map.sites[city].name = "Ёжик".into();
        let second = reference(&map).unwrap().0;
        let a = image::load_from_memory(&first.bytes).unwrap().to_rgb8();
        let b = image::load_from_memory(&second.bytes).unwrap().to_rgb8();
        let projection = Projection::new(map_bounds(&map.settings), w, h);
        let (cx, cy) = projection.pixel(hex.center());
        let mut text_pixels = 0;
        let mut faction_ink = 0;
        for (x, y, color) in a.enumerate_pixels() {
            if color != b.get_pixel(x, y) {
                assert!((f64::from(x) - cx).abs() < 130.0 && (f64::from(y) - cy).abs() < 70.0);
                text_pixels += 1;
            }
            if (f64::from(x) - cx).hypot(f64::from(y) - cy) < projection.scale()
                && *color == faction_color(0)
            {
                faction_ink += 1;
            }
        }
        assert!(
            text_pixels > 60 && faction_ink > 30,
            "{text_pixels} text, {faction_ink} faction"
        );
        let dungeon = map
            .sites
            .iter_mut()
            .find(|s| s.kind == gml_world::atlas::SiteKind::Dungeon)
            .unwrap();
        dungeon.name = "Тайный склеп".into();
        assert_eq!(reference(&map).unwrap().0, second);
    }

    #[test]
    fn road_and_bridge_ink_follow_the_same_curves_as_the_atlas() {
        let atlas = WorldAtlas::generate(42, AtlasSettings::default()).unwrap();
        let projection = Projection { sx: 24.0, sy: 24.0 };
        let mut image = RgbImage::new(2048, 1400);
        marks::draw_routes(
            &mut image,
            &atlas,
            projection,
            &atlas.geography.path_bends(),
        );
        let color_at = |point| {
            let (x, y) = projection.pixel(point);
            image[(x as u32, y as u32)]
        };
        assert!(atlas
            .geography
            .roads
            .iter()
            .any(|r| color_at(r.point(0.5)) == Rgb([238, 195, 126])));
        assert!(!atlas.geography.bridges.is_empty());
        for bridge in &atlas.geography.bridges {
            let color = color_at(bridge.road.point(f64::from(bridge.road_t) / 1000.0));
            assert!(color[0] >= 240 && color[1] >= 225, "{color:?}");
        }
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
