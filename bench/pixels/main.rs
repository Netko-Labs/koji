//! Races `pixels.koji` against the Rust that ships and against tuned Rust. All
//! have to agree on every byte; with `check` that is all it looks at.

mod ffi;
mod shipped;
mod tuned;

use std::hint::black_box;
use std::time::Instant;

use ffi::{Pixel, Shape};
use shipped::{Canvas, Rgba};

const COLOR: Rgba = Rgba(90, 140, 230, 217);
const PIXEL: Pixel = Pixel { r: 90, g: 140, b: 230, a: 217 };

fn noise(n: usize) -> Vec<u8> {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 32) as u8
    };
    std::iter::repeat_with(next).take(n).collect()
}

/// Premultiplied, a third clear and a third solid, as icons are.
fn icon(n: usize) -> Vec<u8> {
    let mut data = noise(n * 4);
    for p in data.chunks_exact_mut(4) {
        let a = [0, 255, p[3]][usize::from(p[3] % 3)];
        p[3] = a;
        for c in &mut p[..3] {
            *c = (u32::from(*c) * u32::from(a) / 255) as u8;
        }
    }
    data
}

struct Race {
    only_check: bool,
    agree: bool,
}

impl Race {
    /// `work` in the three ways, each on a copy of `start`.
    fn run(&mut self, name: &str, start: &[u8], mut work: impl FnMut(usize, &mut [u8])) {
        let outs = [0, 1, 2].map(|way| {
            let mut data = start.to_vec();
            work(way, &mut data);
            data
        });
        for (way, out) in ["shipped", "tuned", "koji"].iter().zip(&outs) {
            if let Some(at) = (0..out.len()).find(|at| out[*at] != outs[0][*at]) {
                println!("{name}: {way} has {} at {at}, not {}", out[at], outs[0][at]);
                self.agree = false;
            }
        }
        if self.only_check {
            return;
        }
        // Rounds in turn, and the median of each: what disturbs one disturbs all.
        let pixels = start.len() / 4;
        let reps = (3_000_000 / pixels).clamp(1, 4000);
        let mut times = [const { Vec::new() }; 3];
        let mut data = start.to_vec();
        for _ in 0..25 {
            for (way, times) in times.iter_mut().enumerate() {
                let mut spent = 0;
                for _ in 0..reps {
                    data.copy_from_slice(start);
                    let started = Instant::now();
                    work(way, black_box(&mut data));
                    spent += started.elapsed().as_nanos();
                }
                times.push(spent as f64 / (reps * pixels) as f64);
            }
        }
        let [shipped, tuned, koji] = times.map(|mut times| {
            times.sort_by(f64::total_cmp);
            times[times.len() / 2]
        });
        let (a, b) = (shipped / koji, tuned / koji);
        println!("{name:24}{shipped:9.3}{tuned:9.3}{koji:9.3}   x{a:.1} shipped, x{b:.1} tuned");
    }
}

fn main() {
    let only_check = std::env::args().nth(1).is_some_and(|arg| arg == "check");
    let mut race = Race { only_check, agree: true };
    if !only_check {
        println!("{:24}{:>9}{:>9}{:>9}   ns a pixel, median", "", "shipped", "tuned", "koji");
    }
    race.run("icon to BGRA 64x64", &icon(64 * 64), |way, d| match way {
        0 => shipped::straight(d),
        1 => tuned::straight(d),
        _ => ffi::straight(d),
    });
    race.run("swap red, blue 64x64", &icon(64 * 64), |way, d| match way {
        0 => shipped::swap_red_blue(d),
        1 => tuned::swap_red_blue(d),
        _ => ffi::swap_red_blue(d),
    });
    race.run("drag icon 128x128", &icon(128 * 128), |way, d| match way {
        0 => shipped::premultiply(d),
        1 => tuned::premultiply(d),
        _ => ffi::premultiply(d),
    });
    let (w, h) = (1920, 1200);
    let screen = noise(w * h * 4);
    race.run("screenshot 1920x1200", &vec![0; w * h * 4], |way, d| match way {
        0 => shipped::copy(&screen, d, w, h, w * 4),
        1 => tuned::copy(&screen, d, w, h, w * 4),
        _ => ffi::copy(&screen, d, w, w),
    });
    for (name, w, h, s) in [
        ("button 32x32", 32, 32, [16., 16., 28., 28., 14., 0.]),
        ("pill 480x72", 480, 72, [240., 36., 470., 64., 32., 0.]),
        ("ring 480x72", 480, 72, [240., 36., 470., 64., 32., 1.5]),
    ] {
        let [cx, cy, width, height, radius, stroke] = s;
        let shape = Shape { cx, cy, width, height, radius, stroke };
        let ring = (stroke > 0.0).then_some(stroke);
        race.run(name, &icon(w * h), |way, d| match way {
            0 => on_canvas(d, w, |c| c.rounded(cx, cy, width, height, radius, COLOR, ring)),
            1 => tuned::rounded(d, w, h, s, COLOR, ring),
            _ => ffi::rounded(d, w, h, &shape, &PIXEL),
        });
    }
    let (w, h, radius) = (1200, 40, 12.0);
    race.run("title bar 1200x40", &icon(w * h), |way, d| match way {
        0 => on_canvas(d, w, |c| c.fill_top_rounded(COLOR, radius)),
        1 => tuned::fill_top_rounded(d, w, h, radius, COLOR),
        _ => ffi::fill_top_rounded(d, w, h, radius, &PIXEL),
    });
    for (name, from, to) in [("cursor 64 to 48", 64, 48), ("cursor 96 to 30", 96, 30)] {
        let theme = icon(from * from);
        let (was, is) = ((from as u32, from as u32), (to as u32, to as u32));
        race.run(name, &vec![0; to * to * 4], |way, d| match way {
            0 => d.copy_from_slice(&shipped::resample(&theme, was, is)),
            1 => tuned::resample(&theme, from, from, d, to, to),
            _ => ffi::resample(&theme, from, d, to),
        });
    }
    if !race.agree {
        std::process::exit(1);
    }
}

/// The shipped canvas owns its pixels. The two copies this takes are under 1%
/// of what drawing on them does.
fn on_canvas(data: &mut [u8], width: usize, draw: impl FnOnce(&mut Canvas)) {
    let height = data.len() / 4 / width;
    let mut canvas = Canvas { width: width as i32, height: height as i32, pixels: data.to_vec() };
    draw(&mut canvas);
    data.copy_from_slice(&canvas.pixels);
}
