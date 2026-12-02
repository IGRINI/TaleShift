use std::collections::BTreeMap;

use gml_world::atlas::WorldAtlas;
use image::{Rgb, RgbImage};

use super::{blend, color, map_bounds, Projection};

#[derive(Clone, Copy, Default)]
struct Sample {
    weights: [(u8, f32); 9],
    count: u8,
    winner: u8,
    best: f32,
}

impl Sample {
    fn add(&mut self, ink: u8, weight: f32) {
        let count = usize::from(self.count);
        let index = self.weights[..count]
            .iter()
            .position(|v| v.0 == ink)
            .unwrap_or(count);
        if index == count {
            self.weights[index].0 = ink;
            self.count += 1;
        }
        self.weights[index].1 += weight;
        if self.weights[index].1 > self.best {
            self.winner = ink;
            self.best = self.weights[index].1;
        }
    }

    fn weight(&self, ink: u8) -> f32 {
        self.weights[..usize::from(self.count)]
            .iter()
            .find(|v| v.0 == ink)
            .map_or(0.0, |v| v.1)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lattice(seed: u32, x: i32, y: i32) -> [f32; 2] {
    let mut hash = seed ^ (x as u32).wrapping_mul(0x9e3779b9) ^ (y as u32).wrapping_mul(0x85ebca6b);
    hash = (hash ^ (hash >> 16)).wrapping_mul(0x21f0aaad);
    hash = (hash ^ (hash >> 15)).wrapping_mul(0x735a2d97);
    hash ^= hash >> 15;
    [
        (hash & 65535) as f32 / 32767.5 - 1.0,
        (hash >> 16) as f32 / 32767.5 - 1.0,
    ]
}

fn noise(seed: u32, x: f32, y: f32) -> [f32; 2] {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (smooth(x - ix as f32), smooth(y - iy as f32));
    let a = lattice(seed, ix, iy);
    let b = lattice(seed, ix + 1, iy);
    let c = lattice(seed, ix, iy + 1);
    let d = lattice(seed, ix + 1, iy + 1);
    std::array::from_fn(|i| lerp(lerp(a[i], b[i], tx), lerp(c[i], d[i], tx), ty))
}

struct Surface {
    seed: u32,
    width: i32,
    height: i32,
    inks: Vec<Rgb<u8>>,
    cells: Vec<u8>,
}

impl Surface {
    fn new(map: &WorldAtlas, background: Rgb<u8>) -> Self {
        let mut inks = vec![background];
        let mut ink_index = |ink| {
            let i = inks.iter().position(|c| *c == ink).unwrap_or_else(|| {
                inks.push(ink);
                inks.len() - 1
            });
            i as u8
        };
        let palette: BTreeMap<_, _> = map
            .biomes
            .iter()
            .map(|b| {
                let base = color(&b.color);
                (
                    b.id.as_str(),
                    [ink_index(base), ink_index(blend(base, Rgb([255; 3]), 0.18))],
                )
            })
            .collect();
        let cells = map
            .tiles
            .iter()
            .map(|t| palette[t.biome_id()][usize::from(map.geography.is_lake(t.hex()))])
            .collect();
        Self {
            seed: u32::from(map.settings.width) << 16 | u32::from(map.settings.height),
            width: map.settings.width.into(),
            height: map.settings.height.into(),
            inks,
            cells,
        }
    }

    fn sample(&self, x: f32, y: f32) -> Sample {
        let broad = noise(self.seed, x * 0.67, y * 0.67);
        let local = noise(self.seed ^ 47, x * 1.64, y * 1.64);
        let detail = noise(self.seed ^ 131, x * 3.8, y * 3.8);
        let warp = |axis: usize| {
            (broad[axis] * 0.27 + local[axis] * 0.14 + detail[axis] * 0.055).clamp(-0.26, 0.26)
        };
        let (x, y) = (x + warp(0), y + warp(1));
        let spacing = 3.0_f32.sqrt();
        let row = ((y - 1.0) / 1.5).round() as i32;
        let mut sample = Sample::default();
        for r in row - 1..=row + 1 {
            let dy = y - (1.0 + r as f32 * 1.5);
            let offset = 0.5 + 0.5 * (r & 1) as f32;
            let col = (x / spacing - offset).round() as i32;
            for c in col - 1..=col + 1 {
                let dx = x - (c as f32 + offset) * spacing;
                let w = 1.0 - (dx * dx + dy * dy) / 4.5;
                if w > 0.0 {
                    let ink = if (0..self.width).contains(&c) && (0..self.height).contains(&r) {
                        self.cells[(r * self.width + c) as usize]
                    } else {
                        0
                    };
                    sample.add(ink, w * w * w);
                }
            }
        }
        sample
    }
}

fn paint_patch(
    image: &mut RgbImage,
    surface: &Surface,
    rect: [u32; 4],
    samples: [&Sample; 4],
    scale: f32,
) {
    let [left, top, right, bottom] = rect;
    let winner = samples[0].winner;
    if samples.iter().all(|s| s.winner == winner) {
        if winner == 0 {
            return;
        }
        let ink = surface.inks[usize::from(winner)].0;
        let width = image.width();
        for y in top..bottom {
            let range = ((y * width + left) * 3) as usize..((y * width + right) * 3) as usize;
            for pixel in image.as_mut()[range].chunks_exact_mut(3) {
                pixel.copy_from_slice(&ink);
            }
        }
        return;
    }
    let mut candidates = [(0u8, [0.0; 4]); 4];
    let mut count = 0;
    for sample in samples {
        if !candidates[..count]
            .iter()
            .any(|(ink, _)| *ink == sample.winner)
        {
            candidates[count] = (sample.winner, samples.map(|s| s.weight(sample.winner)));
            count += 1;
        }
    }
    for y in top..bottom {
        let v = (y as f32 + 0.5 - top as f32) / (bottom - top) as f32;
        for x in left..right {
            let u = (x as f32 + 0.5 - left as f32) / (right - left) as f32;
            let mut first = (0, f32::NEG_INFINITY);
            let mut second = first;
            for &(ink, [tl, tr, bl, br]) in &candidates[..count] {
                let score = lerp(lerp(tl, tr, u), lerp(bl, br, u), v);
                if score > first.1 {
                    second = first;
                    first = (ink, score);
                } else if score > second.1 {
                    second = (ink, score);
                }
            }
            let a = surface.inks[usize::from(first.0)];
            let mix = (0.5 - (first.1 - second.1) * scale * 0.42).max(0.0);
            image[(x, y)] = if mix > 0.0 {
                blend(a, surface.inks[usize::from(second.0)], f64::from(mix))
            } else {
                a
            };
        }
    }
}

pub(super) fn draw(map: &WorldAtlas, width: u32, height: u32, background: Rgb<u8>) -> RgbImage {
    let surface = Surface::new(map, background);
    let projection = Projection::new(map_bounds(&map.settings), width, height);
    let scale = projection.scale() as f32;
    let step = (scale * 0.15).round().clamp(2.0, 9.0) as usize;
    let cols: Vec<_> = (0..width).step_by(step).chain([width]).collect();
    let row = |y: u32| -> Vec<_> {
        cols.iter()
            .map(|&x| {
                surface.sample(
                    x as f32 / projection.sx as f32,
                    y as f32 / projection.sy as f32,
                )
            })
            .collect()
    };
    let mut image = RgbImage::from_pixel(width, height, background);
    let mut top = row(0);
    for y in (0..height).step_by(step) {
        let end = (y + step as u32).min(height);
        let bottom = row(end);
        for (i, pair) in cols.windows(2).enumerate() {
            paint_patch(
                &mut image,
                &surface,
                [pair[0], y, pair[1], end],
                [&top[i], &top[i + 1], &bottom[i], &bottom[i + 1]],
                scale,
            );
        }
        top = bottom;
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::atlas::{AtlasHex, AtlasSettings, AtlasTile, Biome};

    fn test_map(width: u16, height: u16, biome: impl Fn(u16, u16) -> Biome) -> WorldAtlas {
        let settings = AtlasSettings {
            width,
            height,
            ..Default::default()
        };
        let mut tiles = Vec::new();
        for y in 0..height {
            for x in 0..width {
                tiles.push(AtlasTile {
                    x,
                    y,
                    biome: biome(x, y),
                    biome_id: None,
                    region_id: None,
                });
            }
        }
        WorldAtlas {
            seed: 46,
            settings,
            tiles,
            sites: Vec::new(),
            geography: Default::default(),
            biomes: gml_world::atlas::default_biomes(),
            factions: Vec::new(),
            regions: Vec::new(),
        }
    }

    #[test]
    fn organic_shorelines_preserve_islets_and_continuous_one_hex_strips() {
        let mut map = test_map(16, 12, |x, y| {
            if (x == 2 && matches!(y, 2 | 8)) || x == 4 || (x >= 7 && x != 10) {
                Biome::Plains
            } else {
                Biome::Ocean
            }
        });
        let sea = color(&map.biome_at(AtlasHex { x: 0, y: 1 }).unwrap().color);
        let land = color(&map.biome_at(AtlasHex { x: 2, y: 2 }).unwrap().color);
        let (w, h) = (800, 520);
        let image = draw(&map, w, h, sea);
        let projection = Projection::new(map_bounds(&map.settings), w, h);
        map.seed = u32::MAX;
        assert!(draw(&map, w, h, sea) == image);
        for (x, expected) in [(4, land), (10, sea)] {
            for y in 0..map.settings.height - 1 {
                let a = projection.pixel(AtlasHex { x, y }.center());
                let b = projection.pixel(AtlasHex { x, y: y + 1 }.center());
                for t in 0..=16 {
                    let t = f64::from(t) / 16.0;
                    let px = (a.0 + (b.0 - a.0) * t) as u32;
                    let py = (a.1 + (b.1 - a.1) * t) as u32;
                    assert_eq!(image[(px, py)], expected);
                }
            }
        }
        let outline = |hex: AtlasHex| {
            let (cx, cy) = projection.pixel(hex.center());
            (-27..=27)
                .flat_map(|dy| (-27..=27).map(move |dx| (dx, dy)))
                .map(|(dx, dy)| image[((cx as i32 + dx) as u32, (cy as i32 + dy) as u32)] == land)
                .collect::<Vec<_>>()
        };
        let first = outline(AtlasHex { x: 2, y: 2 });
        let second = outline(AtlasHex { x: 2, y: 8 });
        assert!(first[27 * 55 + 27] && second[27 * 55 + 27]);
        assert!(first.iter().zip(second).filter(|(a, b)| **a != *b).count() > 35);
    }

    #[test]
    fn full_size_reference_keeps_dense_biome_centers_at_their_palette_colors() {
        let map = test_map(160, 120, |x, y| {
            [
                Biome::Ocean,
                Biome::Coast,
                Biome::Mountains,
                Biome::Forest,
                Biome::Plains,
            ][usize::from((x + 2 * y) % 5)]
        });
        let (width, height) = (2048, 1328);
        let projection = Projection::new(map_bounds(&map.settings), width, height);
        let started = std::time::Instant::now();
        let image = draw(&map, width, height, Rgb([77, 90, 130]));
        eprintln!("160×120 hexes at {width}×{height}: {:?}", started.elapsed());
        for tile in &map.tiles {
            let (x, y) = projection.pixel(tile.hex().center());
            assert_eq!(
                image[(x as u32, y as u32)],
                color(&map.biome_at(tile.hex()).unwrap().color)
            );
        }
    }
}
