use gml_world::atlas::{AtlasPathBends, SiteKind, WorldAtlas};
use image::{Rgb, RgbImage};

use super::{stroke_curve, stroke_line, Projection};

const PAPER: Rgb<u8> = Rgb([255, 247, 215]);
const INK: Rgb<u8> = Rgb([55, 42, 42]);
const ROAD: Rgb<u8> = Rgb([238, 195, 126]);
const ROAD_EDGE: Rgb<u8> = Rgb([114, 78, 60]);

pub(in crate::atlas) fn faction_color(index: usize) -> Rgb<u8> {
    let hue = (12.0 + index as f64 * 137.508).rem_euclid(360.0);
    let channel = |shift: f64| {
        let k = (shift + hue / 30.0) % 12.0;
        (255.0 * (0.45 - 0.30 * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0))).round() as u8
    };
    Rgb([channel(0.0), channel(8.0), channel(4.0)])
}

pub(super) fn draw_routes(
    image: &mut RgbImage,
    map: &WorldAtlas,
    projection: Projection,
    bends: &AtlasPathBends,
) {
    let scale = projection.scale();
    for (width, color) in [(0.0825, ROAD_EDGE), (0.045, ROAD)] {
        let radius = (scale * width).max(width * 12.0);
        for road in &map.geography.roads {
            let (start, end) = bends.road_span(*road);
            stroke_curve(
                image,
                projection,
                |t| road.point(start + (end - start) * t),
                radius,
                color,
            );
        }
        for bend in &bends.roads {
            stroke_curve(image, projection, |t| bend.point(t), radius, color);
        }
    }
    for bridge in &map.geography.bridges {
        let t = f64::from(bridge.road_t) / 1000.0;
        let center = projection.pixel(bridge.road.point(t));
        let before = projection.pixel(bridge.road.point((t - 0.01).max(0.0)));
        let after = projection.pixel(bridge.road.point((t + 0.01).min(1.0)));
        let dx = after.0 - before.0;
        let dy = after.1 - before.1;
        let norm = dx.hypot(dy);
        let (ux, uy) = (dx / norm, dy / norm);
        let half_length = (scale * 0.31).max(2.5);
        let half_width = (scale * 0.12).max(1.2);
        let corner = |along: f64, across: f64| {
            (
                center.0 + along * ux - across * uy,
                center.1 + along * uy + across * ux,
            )
        };
        stroke_line(
            image,
            corner(-half_length, 0.0),
            corner(half_length, 0.0),
            half_width,
            PAPER,
        );
        for side in [-half_width, half_width] {
            stroke_line(
                image,
                corner(-half_length, side),
                corner(half_length, side),
                (0.032 * scale).max(0.6),
                INK,
            );
        }
    }
}

pub(super) fn site_radius(scale: f64, kind: SiteKind) -> f64 {
    let factor = if kind == SiteKind::City { 0.62 } else { 0.44 };
    (scale * factor).min(25.0)
}

type Point = (f64, f64);

struct Symbol {
    outline: &'static [Point],
    detail: &'static [[Point; 2]],
    color: Rgb<u8>,
}

fn symbol(kind: SiteKind, settlement: Rgb<u8>) -> Option<Symbol> {
    let (outline, detail, color): (&[Point], &[[Point; 2]], _) = match kind {
        SiteKind::City => (
            &[
                (-1., 0.8),
                (-1., -0.8),
                (-0.65, -0.8),
                (-0.65, -0.4),
                (-0.27, -0.4),
                (-0.27, -1.),
                (0.27, -1.),
                (0.27, -0.4),
                (0.65, -0.4),
                (0.65, -0.8),
                (1., -0.8),
                (1., 0.8),
            ],
            &[
                [(-0.22, 0.8), (-0.22, 0.15)],
                [(-0.22, 0.15), (0.22, 0.15)],
                [(0.22, 0.15), (0.22, 0.8)],
            ],
            settlement,
        ),
        SiteKind::Village => (
            &[
                (-1., -0.12),
                (0., -1.),
                (1., -0.12),
                (0.75, -0.12),
                (0.75, 0.8),
                (-0.75, 0.8),
                (-0.75, -0.12),
            ],
            &[[(-0.70, -0.1), (0.70, -0.1)], [(0., 0.8), (0., 0.32)]],
            settlement,
        ),
        SiteKind::Forest => (
            &[
                (0., -1.),
                (0.65, -0.12),
                (0.38, -0.12),
                (0.95, 0.62),
                (0.15, 0.62),
                (0.15, 1.),
                (-0.15, 1.),
                (-0.15, 0.62),
                (-0.95, 0.62),
                (-0.38, -0.12),
                (-0.65, -0.12),
            ],
            &[],
            Rgb([39, 93, 65]),
        ),
        SiteKind::Cave => (
            &[
                (-1., 0.8),
                (-0.7, -0.45),
                (-0.22, -0.9),
                (0.35, -0.8),
                (0.68, -0.28),
                (1., 0.8),
            ],
            &[
                [(-0.45, 0.8), (-0.18, -0.05)],
                [(-0.18, -0.05), (0.08, -0.18)],
                [(0.08, -0.18), (0.43, 0.8)],
            ],
            Rgb([94, 88, 85]),
        ),
        SiteKind::Temple => (
            &[
                (-1., -0.25),
                (0., -0.95),
                (1., -0.25),
                (0.72, -0.25),
                (0.72, 0.65),
                (1., 0.8),
                (-1., 0.8),
                (-0.72, 0.65),
                (-0.72, -0.25),
            ],
            &[
                [(-0.8, -0.22), (0.8, -0.22)],
                [(-0.3, -0.13), (-0.3, 0.61)],
                [(0.3, -0.13), (0.3, 0.61)],
            ],
            Rgb([162, 108, 73]),
        ),
        SiteKind::Ruin => (
            &[
                (-0.9, 0.8),
                (-0.9, -0.65),
                (-0.45, -0.25),
                (0., -1.),
                (0., -0.22),
                (0.32, 0.0),
                (0.87, -0.44),
                (0.87, 0.8),
            ],
            &[[(-0.25, 0.8), (-0.25, 0.21)], [(-0.25, 0.21), (0.14, 0.21)]],
            Rgb([124, 92, 83]),
        ),
        SiteKind::Shrine => (
            &[(0., -1.), (0.72, -0.14), (0., 0.86), (-0.72, -0.14)],
            &[],
            Rgb([125, 86, 136]),
        ),
        SiteKind::Landmark => (
            &[
                (-0.62, 0.9),
                (-0.32, 0.55),
                (-0.2, -0.59),
                (0., -1.),
                (0.2, -0.59),
                (0.32, 0.55),
                (0.62, 0.9),
            ],
            &[],
            Rgb([173, 129, 66]),
        ),
        SiteKind::Dungeon => return None,
    };
    Some(Symbol {
        outline,
        detail,
        color,
    })
}

fn fill(image: &mut RgbImage, polygon: &[Point], color: Rgb<u8>) {
    let min_y = polygon.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let max_y = polygon.iter().map(|p| p.1).fold(0.0, f64::max);
    let mut crossings = Vec::with_capacity(polygon.len());
    for py in (min_y.floor() as u32)..(max_y.ceil() as u32).min(image.height()) {
        crossings.clear();
        let y = f64::from(py) + 0.5;
        for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            if (a.1 <= y) != (b.1 <= y) {
                crossings.push(a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0));
            }
        }
        crossings.sort_unstable_by(f64::total_cmp);
        for span in crossings.chunks_exact(2) {
            for px in
                ((span[0] - 0.5).ceil() as u32)..((span[1] - 0.5).ceil() as u32).min(image.width())
            {
                image.put_pixel(px, py, color);
            }
        }
    }
}

pub(super) fn draw_sites(image: &mut RgbImage, map: &WorldAtlas, projection: Projection) {
    for site in &map.sites {
        let faction = map
            .factions
            .iter()
            .position(|f| Some(&f.id) == site.faction_id.as_ref());
        let Some(symbol) = symbol(site.kind, faction.map_or(Rgb([162, 94, 63]), faction_color))
        else {
            continue;
        };
        let (cx, cy) = projection.pixel(site.hex().center());
        let radius = site_radius(projection.scale(), site.kind);
        let position = |(x, y): Point| (cx + radius * x, cy + radius * y);
        let vertices: Vec<_> = symbol.outline.iter().copied().map(position).collect();
        let boundary = || vertices.iter().zip(vertices.iter().cycle().skip(1));
        for (&a, &b) in boundary() {
            stroke_line(image, a, b, (radius * 0.15).max(0.9), PAPER);
        }
        fill(image, &vertices, symbol.color);
        for (&a, &b) in boundary() {
            stroke_line(image, a, b, (radius * 0.06).max(0.45), INK);
        }
        for &[a, b] in symbol.detail {
            stroke_line(
                image,
                position(a),
                position(b),
                (radius * 0.07).max(0.5),
                PAPER,
            );
        }
    }
}
