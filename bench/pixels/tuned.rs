//! What a careful Rust programmer writes without `unsafe`: arrays of four, rows
//! cut once, weights worked out once, no branch where a choice will do. The
//! same work as in `pixels.koji`, step by step.

use super::shipped::Rgba;
pub fn swap_red_blue(data: &mut [u8]) {
    for p in data.as_chunks_mut::<4>().0 {
        *p = [p[2], p[1], p[0], p[3]];
    }
}
pub fn straight(data: &mut [u8]) {
    for p in data.as_chunks_mut::<4>().0 {
        let a = p[3] as f32 / 255.;
        let f = |c: u8| if p[3] > 0 { (c as f32 / a) as u8 } else { c };
        *p = [f(p[2]), f(p[1]), f(p[0]), p[3]];
    }
}
pub fn premultiply(data: &mut [u8]) {
    for p in data.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        let f = |c: u8| (c as u32 * a / 255) as u8;
        *p = [f(p[2]), f(p[1]), f(p[0]), p[3]];
    }
}
pub fn copy(from: &[u8], to: &mut [u8], w: usize, h: usize, stride: usize) {
    for (from, to) in from.chunks_exact(w * 4).zip(to.chunks_mut(stride)).take(h) {
        for (q, p) in from.as_chunks::<4>().0.iter().zip(to[..w * 4].as_chunks_mut::<4>().0) {
            *p = [q[2], q[1], q[0], q[3]];
        }
    }
}
pub fn rounded(
    pixels: &mut [u8],
    w: usize,
    h: usize,
    shape: [f32; 6],
    c: Rgba,
    stroke: Option<f32>,
) {
    let [cx, cy, width, height, radius, _] = shape;
    let (hw, hh) = (width / 2.0, height / 2.0);
    let radius = radius.min(hw).min(hh);
    let x0 = (cx - hw - 1.0).floor().max(0.0) as usize;
    let y0 = (cy - hh - 1.0).floor().max(0.0) as usize;
    let x1 = (((cx + hw + 1.0).ceil().max(-1.0) + 1.0) as usize).min(w);
    let y1 = (((cy + hh + 1.0).ceil().max(-1.0) + 1.0) as usize).min(h);
    if x0 >= x1 {
        return;
    }
    let base = f32::from(c.3) / 255.0;
    for y in y0..y1 {
        let qy = (y as f32 + 0.5 - cy).abs() - (hh - radius);
        let down = qy.max(0.0) * qy.max(0.0);
        for (i, p) in
            pixels[(y * w + x0) * 4..(y * w + x1) * 4].as_chunks_mut::<4>().0.iter_mut().enumerate()
        {
            let qx = ((x0 + i) as f32 + 0.5 - cx).abs() - (hw - radius);
            let outside = (qx.max(0.0) * qx.max(0.0) + down).sqrt();
            let mut distance = outside + qx.max(qy).min(0.0) - radius;
            if let Some(stroke) = stroke {
                distance = (distance + stroke / 2.0).abs() - stroke / 2.0;
            }
            let coverage = (0.5 - distance).clamp(0.0, 1.0);
            let alpha = base * coverage;
            let f =
                |s: u8, d: u8| (f32::from(s) * alpha + f32::from(d) * (1.0 - alpha)).round() as u8;
            let new = [
                f(c.0, p[0]),
                f(c.1, p[1]),
                f(c.2, p[2]),
                (alpha * 255.0 + f32::from(p[3]) * (1.0 - alpha)).round() as u8,
            ];
            *p = if coverage <= 0.0 { *p } else { new };
        }
    }
}

fn blend(p: &mut [u8; 4], c: Rgba, base: f32, coverage: f32) {
    let alpha = base * coverage;
    let f = |s: u8, d: u8| (f32::from(s) * alpha + f32::from(d) * (1.0 - alpha)).round() as u8;
    let new = [
        f(c.0, p[0]),
        f(c.1, p[1]),
        f(c.2, p[2]),
        (alpha * 255.0 + f32::from(p[3]) * (1.0 - alpha)).round() as u8,
    ];
    *p = if coverage <= 0.0 { *p } else { new };
}
pub fn fill_top_rounded(pixels: &mut [u8], width: usize, height: usize, radius: f32, c: Rgba) {
    let (w, h) = (width as f32, height as f32);
    let base = f32::from(c.3) / 255.0;
    for (y, row) in pixels.chunks_exact_mut(width * 4).enumerate().take(height) {
        let py = y as f32 + 0.5;
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let px = x as f32 + 0.5;
            let corner = py < radius && (px < radius || px > w - radius);
            let cx = if px < radius { radius } else { w - radius };
            let distance = ((px - cx) * (px - cx) + (py - radius) * (py - radius)).sqrt();
            let coverage = if corner {
                (radius - distance + 0.5).clamp(0.0, 1.0)
            } else if py <= h {
                1.0
            } else {
                0.0
            };
            blend(p, c, base, coverage);
        }
    }
}
struct Cover {
    first: usize,
    weights: Vec<f32>,
}
fn covers(count: usize, step: f32, most: usize) -> Vec<Cover> {
    (0..count)
        .map(|n| {
            let (from, to) = (n as f32 * step, (n + 1) as f32 * step);
            let (first, last) = (from.floor() as usize, (to.ceil() as usize).min(most));
            Cover {
                first,
                weights: (first..last)
                    .map(|s| to.min(s as f32 + 1.0) - from.max(s as f32))
                    .collect(),
            }
        })
        .collect()
}
pub fn resample(pixels: &[u8], w: usize, h: usize, out: &mut [u8], tw: usize, th: usize) {
    let across = covers(tw, w as f32 / tw as f32, w);
    let down = covers(th, h as f32 / th as f32, h);
    let pixels = pixels.as_chunks::<4>().0;
    for (rows, out) in down.iter().zip(out.chunks_exact_mut(tw * 4)) {
        for (to, columns) in out.as_chunks_mut::<4>().0.iter_mut().zip(&across) {
            let (mut total, mut area) = ([0f32; 4], 0f32);
            for (sy, wy) in rows.weights.iter().enumerate() {
                let start = (rows.first + sy) * w + columns.first;
                for (p, wx) in
                    pixels[start..start + columns.weights.len()].iter().zip(&columns.weights)
                {
                    let weight = wy * wx;
                    if weight <= 0.0 {
                        continue;
                    }
                    for (t, c) in total.iter_mut().zip(p) {
                        *t += f32::from(*c) * weight;
                    }
                    area += weight;
                }
            }
            *to = total.map(|t| (t / area.max(f32::EPSILON)).round() as u8);
        }
    }
}
