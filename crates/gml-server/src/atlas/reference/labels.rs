use std::sync::LazyLock;

use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
use gml_world::atlas::{SiteKind, WorldAtlas};
use image::{GrayImage, Luma, Rgb, RgbImage};

use super::{blend, marks::site_radius, Projection};

static FONT: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../fonts/DejaVuSerif.ttf"))
        .expect("embedded atlas font")
});

#[derive(Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

struct Layout {
    occupied: GrayImage,
    width: i32,
    height: i32,
}

impl Layout {
    fn new(width: u32, height: u32) -> Self {
        Self {
            occupied: GrayImage::new(width.div_ceil(4), height.div_ceil(4)),
            width: width as i32,
            height: height as i32,
        }
    }

    fn cells(&self, rect: Rect) -> impl Iterator<Item = (u32, u32)> {
        let left = rect.x.max(0) as u32 / 4;
        let top = rect.y.max(0) as u32 / 4;
        let right = (rect.x + rect.w).clamp(0, self.width) as u32;
        let bottom = (rect.y + rect.h).clamp(0, self.height) as u32;
        (top..bottom.div_ceil(4)).flat_map(move |y| (left..right.div_ceil(4)).map(move |x| (x, y)))
    }

    fn fits(&self, rect: Rect) -> bool {
        rect.x >= 0
            && rect.y >= 0
            && rect.x + rect.w <= self.width
            && rect.y + rect.h <= self.height
            && self.cells(rect).all(|(x, y)| self.occupied[(x, y)][0] == 0)
    }

    fn reserve(&mut self, rect: Rect) {
        for (x, y) in self.cells(rect) {
            self.occupied[(x, y)] = Luma([1]);
        }
    }
}

fn text_width(text: &str, size: PxScale) -> f32 {
    let scaled = FONT.as_scaled(size);
    let mut previous = None;
    let mut width = 0.0;
    for ch in text.chars() {
        let glyph = FONT.glyph_id(ch);
        if let Some(prev) = previous {
            width += scaled.kern(prev, glyph);
        }
        width += scaled.h_advance(glyph);
        previous = Some(glyph);
    }
    width
}

fn lines(text: &str, size: PxScale, max_width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            let next_width =
                text_width(&line, size) + text_width(" ", size) + text_width(word, size);
            if next_width > max_width {
                lines.push(std::mem::take(&mut line));
            } else {
                line.push(' ');
            }
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn letter(image: &mut RgbImage, rect: Rect, lines: &[String], size: PxScale) {
    let scaled = FONT.as_scaled(size);
    let mut mask = GrayImage::new(rect.w as u32, rect.h as u32);
    for (row, line) in lines.iter().enumerate() {
        let mut x = ((rect.w as f32 - text_width(line, size)) / 2.0).round();
        let y = 2.0 + scaled.ascent() + row as f32 * size.y.ceil();
        let mut prev = None;
        for ch in line.chars() {
            let id = FONT.glyph_id(ch);
            if let Some(previous) = prev {
                x += scaled.kern(previous, id);
            }
            if let Some(glyph) = FONT.outline_glyph(id.with_scale_and_position(size, point(x, y))) {
                let start = glyph.px_bounds().min;
                glyph.draw(|dx, dy, coverage| {
                    let (px, py) = (start.x as i32 + dx as i32, start.y as i32 + dy as i32);
                    if (0..rect.w).contains(&px) && (0..rect.h).contains(&py) {
                        let alpha = &mut mask[(px as u32, py as u32)][0];
                        *alpha = (*alpha).max((coverage * 255.0).round() as u8);
                    }
                });
            }
            x += scaled.h_advance(id);
            prev = Some(id);
        }
    }
    for (x, y, alpha) in mask.enumerate_pixels() {
        let mut halo = 0;
        for py in y.saturating_sub(1)..=(y + 1).min(mask.height() - 1) {
            for px in x.saturating_sub(1)..=(x + 1).min(mask.width() - 1) {
                halo = halo.max(mask[(px, py)][0]);
            }
        }
        if halo > 0 {
            let pixel = image.get_pixel_mut(rect.x as u32 + x, rect.y as u32 + y);
            let paper = blend(*pixel, Rgb([255, 247, 215]), f64::from(halo) / 255.0);
            *pixel = blend(paper, Rgb([39, 38, 37]), f64::from(alpha[0]) / 255.0);
        }
    }
}

pub(super) fn draw(image: &mut RgbImage, map: &WorldAtlas, projection: Projection) {
    let mut layout = Layout::new(image.width(), image.height());
    for site in map.sites.iter().filter(|s| s.kind != SiteKind::Dungeon) {
        let (x, y) = projection.pixel(site.hex().center());
        let radius = site_radius(projection.scale(), site.kind) + 1.0;
        layout.reserve(Rect {
            x: (x - radius).floor() as i32,
            y: (y - radius).floor() as i32,
            w: (2.0 * radius).ceil() as i32,
            h: (2.0 * radius).ceil() as i32,
        });
    }
    for label in map.map_labels(&map.tiles, &map.sites) {
        let region = label.kind == "region";
        let size = match label.kind.as_str() {
            "region" => (projection.scale() * 0.94).clamp(18.0, 32.0),
            "city" => (projection.scale() * 0.82).clamp(16.0, 26.0),
            _ => (projection.scale() * 0.70).clamp(14.0, 23.0),
        };
        let size = PxScale::from(size as f32);
        let lines = lines(&label.text, size, (image.width() as f32 * 0.5).min(270.0));
        if lines.is_empty()
            || lines.len() > 4
            || label
                .text
                .chars()
                .any(|c| !c.is_whitespace() && FONT.glyph_id(c).0 == 0)
        {
            continue;
        }
        let w = lines
            .iter()
            .map(|line| text_width(line, size))
            .fold(0.0, f32::max)
            .ceil() as i32
            + 6;
        let h = size.y.ceil() as i32 * lines.len() as i32 + 4;
        let (cx, cy) = projection.pixel(label.hex.center());
        let (cx, cy) = (cx.round() as i32, cy.round() as i32);
        let gap = (site_radius(projection.scale(), SiteKind::City) + 5.0).ceil() as i32;
        let candidates = [
            (cx - w / 2, if region { cy - h / 2 } else { cy + gap }),
            (cx - w / 2, cy - gap - h),
            (cx + gap, cy - h / 2),
            (cx - gap - w, cy - h / 2),
            (cx - w / 2, cy + gap),
            (cx + gap, cy + gap),
            (cx - gap - w, cy + gap),
            (cx + gap, cy - gap - h),
            (cx - gap - w, cy - gap - h),
        ];
        if let Some(rect) = candidates
            .into_iter()
            .map(|(x, y)| Rect { x, y, w, h })
            .find(|r| layout.fits(*r))
        {
            layout.reserve(rect);
            letter(image, rect, &lines, size);
        }
    }
}
