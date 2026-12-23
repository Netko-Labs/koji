//! Numbers side by side in SIMD registers. The loops run over a constant
//! length, which LLVM turns into vector instructions on every target.

use std::array::from_fn;
use std::ops::{Add, BitAnd, BitOr, Div, Index, IndexMut, Mul, Neg, Not, Sub};

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C, align(16))]
pub struct Lanes<T, const N: usize>(pub [T; N]);

/// One bool a lane, all ones or all zeros, as a comparison leaves them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C, align(16))]
pub struct Mask<const N: usize>([u32; N]);

/// The number of a lane. Only walking a mask makes one, so it is under `N`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lane<const N: usize>(u32);

/// The set lanes of a mask, from either end.
#[derive(Clone, Copy, Debug)]
pub struct SetLanes<const N: usize>(u32);

impl<T: Copy, const N: usize> Lanes<T, N> {
    #[inline(always)]
    pub const fn splat(value: T) -> Self {
        Self([value; N])
    }

    #[inline(always)]
    pub fn select(mask: Mask<N>, yes: Self, no: Self) -> Self {
        Self(from_fn(|i| if mask.0[i] != 0 { yes.0[i] } else { no.0[i] }))
    }

    #[inline(always)]
    pub fn map(self, f: impl Fn(T) -> T) -> Self {
        Self(from_fn(|i| f(self.0[i])))
    }

    #[inline(always)]
    fn compare(self, other: Self, f: impl Fn(&T, &T) -> bool) -> Mask<N> {
        Mask(from_fn(|i| if f(&self.0[i], &other.0[i]) { !0 } else { 0 }))
    }
}

impl<T: Copy + PartialOrd, const N: usize> Lanes<T, N> {
    #[inline(always)]
    pub fn lt(self, other: Self) -> Mask<N> {
        self.compare(other, T::lt)
    }

    #[inline(always)]
    pub fn le(self, other: Self) -> Mask<N> {
        self.compare(other, T::le)
    }

    #[inline(always)]
    pub fn gt(self, other: Self) -> Mask<N> {
        self.compare(other, T::gt)
    }

    #[inline(always)]
    pub fn ge(self, other: Self) -> Mask<N> {
        self.compare(other, T::ge)
    }

    #[inline(always)]
    pub fn eq(self, other: Self) -> Mask<N> {
        self.compare(other, T::eq)
    }

    #[inline(always)]
    pub fn ne(self, other: Self) -> Mask<N> {
        self.compare(other, T::ne)
    }

    #[inline(always)]
    pub fn min(self, other: Self) -> Self {
        Self(from_fn(|i| if other.0[i] < self.0[i] { other.0[i] } else { self.0[i] }))
    }

    #[inline(always)]
    pub fn max(self, other: Self) -> Self {
        Self(from_fn(|i| if other.0[i] > self.0[i] { other.0[i] } else { self.0[i] }))
    }

    #[inline(always)]
    pub fn least(self) -> T {
        self.0.into_iter().reduce(|a, b| if b < a { b } else { a }).expect("no lanes")
    }

    #[inline(always)]
    pub fn greatest(self) -> T {
        self.0.into_iter().reduce(|a, b| if b > a { b } else { a }).expect("no lanes")
    }
}

impl<const N: usize> Mask<N> {
    pub const NONE: Self = Self([0; N]);

    #[inline(always)]
    pub const fn splat(value: bool) -> Self {
        Self([if value { !0 } else { 0 }; N])
    }

    /// Lane 0 in bit 0.
    #[inline(always)]
    pub fn bits(self) -> u32 {
        const { assert!(N <= 32, "a mask has at most 32 lanes") };
        #[cfg(target_arch = "x86_64")]
        if const { N.is_multiple_of(4) } {
            use std::arch::x86_64::{_mm_loadu_ps, _mm_movemask_ps};
            let mut bits = 0;
            for (i, four) in self.0.chunks_exact(4).enumerate() {
                // SAFETY: SSE is part of x86-64, and `four` is 16 readable bytes.
                let set = unsafe { _mm_movemask_ps(_mm_loadu_ps(four.as_ptr().cast())) };
                bits |= (set as u32) << (i * 4);
            }
            return bits;
        }
        self.0.iter().enumerate().fold(0, |bits, (i, lane)| bits | (lane & 1) << i)
    }

    #[inline(always)]
    pub fn any(self) -> bool {
        self.bits() != 0
    }

    #[inline(always)]
    pub fn all(self) -> bool {
        self.bits() == u32::MAX >> (32 - N)
    }

    #[inline(always)]
    pub fn count(self) -> usize {
        self.bits().count_ones() as usize
    }

    #[inline(always)]
    pub fn lanes(self) -> SetLanes<N> {
        SetLanes(self.bits())
    }
}

impl<const N: usize> Lane<N> {
    #[inline(always)]
    pub fn index(self) -> usize {
        let index = self.0 as usize;
        // SAFETY: a lane comes from a bit of `Mask::bits`, which sets none past N.
        unsafe { std::hint::assert_unchecked(index < N) };
        index
    }
}

impl<const N: usize> Iterator for SetLanes<N> {
    type Item = Lane<N>;

    #[inline(always)]
    fn next(&mut self) -> Option<Lane<N>> {
        (self.0 != 0).then(|| {
            let lane = self.0.trailing_zeros();
            self.0 &= self.0 - 1;
            Lane(lane)
        })
    }
}

impl<const N: usize> DoubleEndedIterator for SetLanes<N> {
    #[inline(always)]
    fn next_back(&mut self) -> Option<Lane<N>> {
        (self.0 != 0).then(|| {
            let lane = 31 - self.0.leading_zeros();
            self.0 ^= 1 << lane;
            Lane(lane)
        })
    }
}

impl<T, const N: usize> Index<usize> for Lanes<T, N> {
    type Output = T;

    #[inline(always)]
    fn index(&self, index: usize) -> &T {
        &self.0[index]
    }
}

impl<T, const N: usize> IndexMut<usize> for Lanes<T, N> {
    #[inline(always)]
    fn index_mut(&mut self, index: usize) -> &mut T {
        &mut self.0[index]
    }
}

macro_rules! lanewise {
    ($($op:ident $f:ident),+) => {$(
        impl<T: Copy + $op<Output = T>, const N: usize> $op for Lanes<T, N> {
            type Output = Self;

            #[inline(always)]
            fn $f(self, other: Self) -> Self {
                Self(from_fn(|i| self.0[i].$f(other.0[i])))
            }
        }
    )+};
}

lanewise!(Add add, Sub sub, Mul mul, Div div);

impl<T: Copy + Neg<Output = T>, const N: usize> Neg for Lanes<T, N> {
    type Output = Self;

    #[inline(always)]
    fn neg(self) -> Self {
        Self(from_fn(|i| -self.0[i]))
    }
}

impl<const N: usize> BitAnd for Mask<N> {
    type Output = Self;

    #[inline(always)]
    fn bitand(self, other: Self) -> Self {
        Self(from_fn(|i| self.0[i] & other.0[i]))
    }
}

impl<const N: usize> BitOr for Mask<N> {
    type Output = Self;

    #[inline(always)]
    fn bitor(self, other: Self) -> Self {
        Self(from_fn(|i| self.0[i] | other.0[i]))
    }
}

impl<const N: usize> Not for Mask<N> {
    type Output = Self;

    #[inline(always)]
    fn not(self) -> Self {
        Self(from_fn(|i| !self.0[i]))
    }
}
