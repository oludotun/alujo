//! Compact a rectangular piano-roll drawing into horizontal bands. Between
//! consecutive rectangle edges every scanline is identical, so shade and
//! upload just one row per band. Nearest sampling expands the bands back
//! to their exact physical heights. The playhead and edit overlays stay live.
use super::*;
use egui::{ColorImage, Mesh, TextureHandle, TextureOptions, Ui};
use std::ops::Range;

struct Strip {
    x: Range<usize>,
    y: Range<usize>,
    color: Color32,
}

pub(crate) struct Scene {
    size: [usize; 2],
    origin: Pos2,
    ppp: f32,
    cuts: Vec<usize>,
    rects: Vec<Strip>,
}
pub(crate) struct Cached {
    image: TextureHandle,
    mesh: Arc<Mesh>,
}
impl Cached {
    #[cfg(test)]
    pub(crate) fn texture_id(&self) -> egui::TextureId {
        self.image.id()
    }
    pub fn draw(&self, ui: &Ui) {
        ui.painter().add(egui::Shape::Mesh(self.mesh.clone()));
    }
}
// Piano keys repeat vertically, even across non-adjacent scanlines.
// Compact in place and compare whole rows before sharing texels. Limit
// lookup work even if every row is distinct (e.g. many expression lanes).
fn pack_rows(mut pixels: Vec<Color32>, width: usize) -> (ColorImage, Vec<usize>) {
    let mut rows = Vec::<usize>::with_capacity(pixels.len() / width);
    let mut used = 0;
    for start in (0..pixels.len()).step_by(width) {
        let src = start..start + width;
        let same = rows.iter().rev().take(6).copied().find(|&row| {
            let other = row * width;
            pixels[start + width / 2] == pixels[other + width / 2]
                && pixels[src.clone()] == pixels[other..other + width]
        });
        if let Some(row) = same {
            rows.push(row);
        } else {
            if used * width != start {
                pixels.copy_within(src, used * width);
            }
            rows.push(used);
            used += 1;
        }
    }
    pixels.truncate(used * width);
    (ColorImage::new([width, used], pixels), rows)
}

impl Scene {
    pub fn new(area: Rect, ppp: f32) -> Self {
        let a = (area.min.to_vec2() * ppp).round();
        let b = (area.max.to_vec2() * ppp).round();
        let size = [(b.x - a.x) as usize, (b.y - a.y) as usize];
        Self {
            size,
            origin: (a / ppp).to_pos2(),
            ppp,
            cuts: vec![0; size[1] + 1],
            rects: Vec::new(),
        }
    }
    pub fn add(&mut self, layer: &Layer, area: Rect, origin: Pos2, scale: Vec2, style: [f32; 4]) {
        if !area.is_positive() {
            return;
        }
        // Match Layer::transform and the shader's minimum note/bar sizes.
        // Round the two viewport edges separately, as egui-wgpu does.
        let offset = (area.min - self.origin) * self.ppp;
        let size = (area.max - self.origin) * self.ppp;
        let scale_px = (size.round() - offset.round()) / area.size();
        let offset = offset.round();
        let start = offset + (origin - area.min) * scale_px;
        let mul = scale * scale_px;
        let end = size.round();
        self.rects.reserve(layer.0.bytes.len() / 20);
        for b in layer.0.bytes.chunks_exact(20) {
            let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            let left = start.x + f(0) * mul.x;
            let top = start.y + f(4) * mul.y;
            if left >= end.x || top >= end.y {
                continue;
            }
            let right = left + ((f(8) - f(0)) * scale.x + style[0]).max(style[2]) * scale_px.x;
            let bottom = top + ((f(12) - f(4)) * scale.y + style[1]).max(style[3]) * scale_px.y;
            if right <= offset.x || bottom <= offset.y {
                continue;
            }
            // A pixel belongs to [left, right) when its centre lies inside.
            let px = |val: f32| (val - 0.5).ceil() as usize;
            let x = px(left.max(offset.x))..px(right.min(end.x)).min(self.size[0]);
            let y = px(top.max(offset.y))..px(bottom.min(end.y)).min(self.size[1]);
            if x.is_empty() || y.is_empty() {
                continue;
            }
            self.cuts[y.start] = 1;
            self.cuts[y.end] = 1;
            self.rects.push(Strip {
                x,
                y,
                color: Color32::from_rgba_premultiplied(b[16], b[17], b[18], b[19]),
            });
        }
    }
    fn rasterize(mut self) -> Option<(ColorImage, Vec<usize>, Vec<usize>)> {
        let mut starts = Vec::new();
        let [w, h] = self.size;
        self.cuts[0] = 1;
        self.cuts[h] = 1;
        for (y, cut) in self.cuts.iter_mut().enumerate() {
            if *cut != 0 {
                starts.push(y);
            }
            *cut = starts.len() - 1;
        }
        let n = starts.len() - 1;
        // Fall back to hardware instances for pathological overdraw.
        let mut budget = 8 * w * h;
        if w == 0 || n == 0 {
            return None;
        }
        let mut pixels = vec![Color32::BLACK; w * n];
        for strip in self.rects {
            let rows = self.cuts[strip.y.start]..self.cuts[strip.y.end];
            budget = budget.checked_sub(rows.len() * strip.x.len())?;
            let c = strip.color;
            for j in rows {
                let dst = &mut pixels[j * w + strip.x.start..j * w + strip.x.end];
                if c.a() == 255 {
                    dst.fill(c);
                } else {
                    for p in dst {
                        let blend = |src: u8, dst: u8| {
                            src.saturating_add(
                                ((dst as u16 * (255 - c.a()) as u16 + 127) / 255) as u8,
                            )
                        };
                        *p = Color32::from_rgb(
                            blend(c.r(), p.r()),
                            blend(c.g(), p.g()),
                            blend(c.b(), p.b()),
                        );
                    }
                }
            }
        }
        let (img, rows) = pack_rows(pixels, w);
        Some((img, starts, rows))
    }
    pub fn finish(self, ui: &Ui, old: Option<Cached>) -> Option<Cached> {
        let origin = self.origin;
        let ppp = self.ppp;
        let (img, starts, rows) = self.rasterize()?;
        let [w, n] = img.resolution();
        let image = if let Some(old) = old {
            let mut image = old.image;
            let [width, height] = image.resolution();
            if width == w && (n..=2 * n).contains(&height) {
                image.set_partial([0, 0], img, TextureOptions::NEAREST);
            } else {
                image.set(img, TextureOptions::NEAREST);
            }
            image
        } else {
            ui.ctx()
                .load_texture("Piano rows", img, TextureOptions::NEAREST)
        };
        let texture_height = image.resolution()[1] as f32;
        let mut mesh = Mesh::with_texture(image.id());
        for (i, pair) in starts.windows(2).enumerate() {
            let y = (rows[i] as f32 + 0.5) / texture_height;
            let to_pos = |x: usize, y: usize| origin + egui::vec2(x as f32, y as f32) / ppp;
            mesh.add_rect_with_uv(
                Rect::from_min_max(to_pos(0, pair[0]), to_pos(w, pair[1])),
                Rect::from_min_max(egui::pos2(0., y), egui::pos2(1., y)),
                Color32::WHITE,
            );
        }
        Some(Cached {
            image,
            mesh: Arc::new(mesh),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn band_edges_preserve_half_pixels_clipping_and_painter_order() {
        let area = Rect::from_min_size(pos2(11., 3.), vec2(512., 30.));
        let mut scene = Scene::new(area, 1.);
        let rect = |x, y, w, h| Rect::from_min_size(pos2(x, y), vec2(w, h));
        let bars = Layer::new(vec![
            (rect(-10., -1., 12., 5.), Color32::BLUE),
            (rect(300.5, 4., 2., 8.), Color32::GREEN),
            (rect(301., 4., 1., 8.), Color32::RED),
            (rect(700., 12., 1., 3.), Color32::WHITE),
        ]);
        scene.add(&bars, area, area.min, Vec2::splat(1.), [0.; 4]);
        let (image, cuts, rows) = scene.rasterize().unwrap();
        assert_eq!(rows, [0, 1, 2]);
        assert_eq!(cuts, [0, 4, 12, 30]);
        assert_eq!(image.resolution(), [512, 3]);
        assert_eq!(image[(0, 0)], Color32::BLUE);
        assert_eq!(image[(2, 0)], Color32::BLACK);
        assert_eq!(image[(300, 1)], Color32::GREEN);
        assert_eq!(image[(301, 1)], Color32::RED);
        assert_eq!(image[(302, 1)], Color32::BLACK);
        assert_eq!(image[(300, 2)], Color32::BLACK);
    }

    #[test]
    fn lane_minimum_width_scales_with_dpi_without_bleeding_into_other_lanes() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(10., 20.));
        let lane = Rect::from_min_size(pos2(0., 10.), vec2(10., 10.));
        let mut scene = Scene::new(area, 1.5);
        let bars = Layer::new(vec![(
            Rect::from_min_size(pos2(1., -0.5), vec2(0., 1.5)),
            Color32::GREEN,
        )]);
        scene.add(&bars, lane, lane.min, vec2(1., 10.), [0., 0., 3., 1.]);
        let (image, cuts, rows) = scene.rasterize().unwrap();
        assert_eq!(rows, [0, 1]);
        assert_eq!(cuts, [0, 15, 30]);
        assert_eq!(image[(1, 0)], Color32::BLACK);
        assert_eq!(image[(1, 1)], Color32::GREEN);
        assert_eq!(image[(5, 1)], Color32::GREEN);
        assert_eq!(image[(6, 1)], Color32::BLACK);
    }

    #[test]
    fn repeated_rows_keep_every_pixel_and_band_index() {
        let mut original = vec![Color32::BLACK; 13 * 128];
        for row in 0..128 {
            original[row * 13 + row % 3] = Color32::RED;
        }
        original[17 * 13 + 12] = Color32::WHITE;
        let (image, rows) = pack_rows(original.clone(), 13);
        assert_eq!(image.resolution(), [13, 4]);
        assert_eq!(rows.len(), 128);
        for (src, row) in original.chunks_exact(13).zip(rows) {
            assert_eq!(src, &image.pixels()[row * 13..row * 13 + 13]);
        }
    }

    #[test]
    fn excessive_overdraw_returns_to_instancing() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(100., 1.));
        let mut scene = Scene::new(area, 1.);
        scene.add(
            &Layer::new(vec![(area, Color32::WHITE); 9]),
            area,
            Pos2::ZERO,
            Vec2::splat(1.),
            [0.; 4],
        );
        assert!(scene.rasterize().is_none());
    }
}
