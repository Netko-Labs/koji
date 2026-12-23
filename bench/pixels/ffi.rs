//! `pixels.h`, as Rust sees it. Bytes go over as whole pixels.

#[repr(C)]
pub struct Pixel {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[repr(C)]
pub struct Shape {
    pub cx: f32,
    pub cy: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub stroke: f32,
}

#[rustfmt::skip]
mod koji {
    use super::{Pixel, Shape};
    unsafe extern "C" {
        pub fn swapRedBlue(p: *mut u8, n: usize);
        pub fn toStraightBgra(p: *mut u8, n: usize);
        pub fn premultiplyBgra(p: *mut u8, n: usize);
        pub fn copyBgra(from: *const u8, n: usize, to: *mut u8, m: usize, width: usize, stride: usize);
        pub fn fillTopRounded(p: *mut u8, n: usize, width: usize, height: usize, radius: f32, color: *const Pixel);
        pub fn rounded(p: *mut u8, n: usize, width: usize, height: usize, shape: *const Shape, color: *const Pixel);
        pub fn resample(p: *const u8, n: usize, width: usize, height: usize, out: *mut u8, m: usize, to_width: usize, to_height: usize);
    }
}

// SAFETY, for all: a slice's own pointer and how many pixels fit in it, and
// Koji checks what it does with them.

pub fn swap_red_blue(d: &mut [u8]) {
    unsafe { koji::swapRedBlue(d.as_mut_ptr(), d.len() / 4) }
}

pub fn straight(d: &mut [u8]) {
    unsafe { koji::toStraightBgra(d.as_mut_ptr(), d.len() / 4) }
}

pub fn premultiply(d: &mut [u8]) {
    unsafe { koji::premultiplyBgra(d.as_mut_ptr(), d.len() / 4) }
}

pub fn copy(from: &[u8], to: &mut [u8], width: usize, stride: usize) {
    let (n, m) = (from.len() / 4, to.len() / 4);
    unsafe { koji::copyBgra(from.as_ptr(), n, to.as_mut_ptr(), m, width, stride) }
}

pub fn fill_top_rounded(d: &mut [u8], w: usize, h: usize, radius: f32, color: &Pixel) {
    unsafe { koji::fillTopRounded(d.as_mut_ptr(), d.len() / 4, w, h, radius, color) }
}

pub fn rounded(d: &mut [u8], w: usize, h: usize, shape: &Shape, color: &Pixel) {
    unsafe { koji::rounded(d.as_mut_ptr(), d.len() / 4, w, h, shape, color) }
}

/// Square to square.
pub fn resample(from: &[u8], side: usize, to: &mut [u8], new: usize) {
    let (n, m) = (from.len() / 4, to.len() / 4);
    unsafe { koji::resample(from.as_ptr(), n, side, side, to.as_mut_ptr(), m, new, new) }
}
