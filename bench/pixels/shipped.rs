//! As shipped, word for word but for the types around it. From mirin:
//! `swap_red_blue` (sumi-wgpu's wgpu_atlas.rs), `premultiply` (sumi-linux's
//! drag_icon.rs) and `swap_rgba_pa_to_bgra` (sumi's color.rs, from Zed's GPUI,
//! Apache-2.0). From dashiOS: `copy` (capture.rs), `resample` (cursor.rs) and
//! `Canvas` (canvas.rs).

pub fn swap_red_blue(data: &mut [u8]) {
    for pixel in data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}
pub fn swap_rgba_pa_to_bgra(color: &mut [u8]) {
    color.swap(0, 2);
    if color[3] > 0 {
        let a = color[3] as f32 / 255.;
        color[0] = (color[0] as f32 / a) as u8;
        color[1] = (color[1] as f32 / a) as u8;
        color[2] = (color[2] as f32 / a) as u8;
    }
}
pub fn straight(data: &mut [u8]) {
    for pixel in data.chunks_exact_mut(4) {
        swap_rgba_pa_to_bgra(pixel);
    }
}
pub fn premultiply(pixels: &mut [u8]) {
    for px in pixels.chunks_exact_mut(4) {
        let a = px[3] as u16;
        let (mut r, mut g, mut b) = (px[0] as u16, px[1] as u16, px[2] as u16);
        r = r * a / 255;
        g = g * a / 255;
        b = b * a / 255;
        px[0] = b as u8;
        px[1] = g as u8;
        px[2] = r as u8;
    }
}
pub fn copy(from: &[u8], pool: &mut [u8], w: usize, h: usize, stride: usize) {
    for y in 0..h {
        let row = y * stride;
        for x in 0..w {
            let src = (y * w + x) * 4;
            let rgba = &from[src..src + 4];
            pool[row + x * 4..row + x * 4 + 4]
                .copy_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
        }
    }
}
pub fn resample(pixels: &[u8], from: (u32, u32), to: (u32, u32)) -> Vec<u8> {
    let (sw, sh) = from;
    let (dw, dh) = to;
    let fx = sw as f32 / dw as f32;
    let fy = sh as f32 / dh as f32;
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for dy in 0..dh {
        let (y0, y1) = (dy as f32 * fy, (dy + 1) as f32 * fy);
        for dx in 0..dw {
            let (x0, x1) = (dx as f32 * fx, (dx + 1) as f32 * fx);
            let mut sum = [0f32; 4];
            let mut area = 0f32;
            for sy in (y0.floor() as u32)..(y1.ceil() as u32).min(sh) {
                let wy = y1.min(sy as f32 + 1.0) - y0.max(sy as f32);
                for sx in (x0.floor() as u32)..(x1.ceil() as u32).min(sw) {
                    let weight = wy * (x1.min(sx as f32 + 1.0) - x0.max(sx as f32));
                    if weight <= 0.0 {
                        continue;
                    }
                    let at = ((sy * sw + sx) * 4) as usize;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total +=
                            f32::from(pixels.get(at + channel).copied().unwrap_or(0)) * weight;
                    }
                    area += weight;
                }
            }
            let at = ((dy * dw + dx) * 4) as usize;
            for (channel, total) in sum.iter().enumerate() {
                out[at + channel] =
                    (total / area.max(f32::EPSILON)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}
#[derive(Clone, Copy)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);
impl Canvas {
    pub fn blend(&mut self, x: i32, y: i32, color: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height || coverage <= 0.0 {
            return;
        }
        let alpha = (f32::from(color.3) / 255.0) * coverage.min(1.0);
        let at = ((y * self.width + x) * 4) as usize;
        let px = &mut self.pixels[at..at + 4];
        for (channel, value) in [color.0, color.1, color.2].into_iter().enumerate() {
            let src = f32::from(value) * alpha;
            px[channel] = (src + f32::from(px[channel]) * (1.0 - alpha)).round() as u8;
        }
        px[3] = (alpha * 255.0 + f32::from(px[3]) * (1.0 - alpha)).round() as u8;
    }
    pub fn fill_top_rounded(&mut self, color: Rgba, radius: f32) {
        let (w, h) = (self.width as f32, self.height as f32);
        for y in 0..self.height {
            for x in 0..self.width {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let coverage = if py < radius && (px < radius || px > w - radius) {
                    let cx = if px < radius { radius } else { w - radius };
                    let distance = ((px - cx).powi(2) + (py - radius).powi(2)).sqrt();
                    (radius - distance + 0.5).clamp(0.0, 1.0)
                } else if py <= h {
                    1.0
                } else {
                    0.0
                };
                self.blend(x, y, color, coverage);
            }
        }
    }
    pub fn rounded(
        &mut self,
        cx: f32,
        cy: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: Rgba,
        stroke: Option<f32>,
    ) {
        let (hw, hh) = (width / 2.0, height / 2.0);
        let radius = radius.min(hw).min(hh);
        let (x0, x1) = ((cx - hw - 1.0).floor() as i32, (cx + hw + 1.0).ceil() as i32);
        let (y0, y1) = ((cy - hh - 1.0).floor() as i32, (cy + hh + 1.0).ceil() as i32);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let qx = (x as f32 + 0.5 - cx).abs() - (hw - radius);
                let qy = (y as f32 + 0.5 - cy).abs() - (hh - radius);
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
                let distance = outside + qx.max(qy).min(0.0) - radius;
                let distance = stroke
                    .map_or(distance, |stroke| (distance + stroke / 2.0).abs() - stroke / 2.0);
                self.blend(x, y, color, (0.5 - distance).clamp(0.0, 1.0));
            }
        }
    }
}
