# Pixels: Koji against the Rust that ships

`bench/pixels/pixels.koji` is ten loops that mirin and dashiOS run on the
processor, as plain per-pixel Koji: no lanes, no intrinsics, no `unsafe`.
`bench/race.sh` races them against the Rust in those two repositories, word for
word, and against tuned safe Rust. Every byte has to be the same, and the tests
check that too.

Nanoseconds a pixel, median, Ryzen AI 9 HX 370. Each side as it is built to ship:
one binary for any x86-64.

| | Rust, shipped | Rust, tuned | Koji | over shipped | over tuned |
| --- | --- | --- | --- | --- | --- |
| icon to BGRA, 64x64 (mirin) | 1.408 | 1.395 | **0.339** | 4.2x | 4.1x |
| swap red and blue, 64x64 (mirin) | 0.207 | 0.207 | **0.026** | 7.9x | 7.9x |
| drag icon, 128x128 (mirin) | 0.760 | 0.781 | **0.205** | 3.7x | 3.8x |
| screenshot, 1920x1200 (Dashi) | 0.28 | 0.20 | **0.12** | 2.4x | 1.8x |
| button, 32x32 (Dashi) | 7.935 | 7.302 | **1.376** | 5.8x | 5.3x |
| pill, 480x72 (Dashi) | 9.118 | 5.583 | **0.873** | 10.4x | 6.4x |
| ring, 480x72 (Dashi) | 2.905 | 5.679 | **0.976** | 3.0x | 5.8x |
| title bar, 1200x40 (Dashi) | 6.216 | 6.088 | **0.521** | 11.9x | 11.7x |
| cursor, 64 to 48 (Dashi) | 22.65 | 10.09 | **4.79** | 4.7x | 2.1x |
| cursor, 96 to 30 (Dashi) | 47.56 | 18.54 | **11.69** | 4.1x | 1.6x |

With `-Ctarget-cpu=x86-64-v3` on the Rust as well, which neither project uses,
Koji is 2.1 to 7.9 times as fast as what ships, and 1.0 to 7.9 times as tuned.

## Whose win it is

Both go through LLVM, so nothing here is out of Rust's reach. It is in what each
hands over:

1. **A pixel is one number.** A struct of small whole numbers is read and written
   as one, so LLVM sees a load, some shifts and a store, and makes lanes of it.
   From four bytes on their own it does not.
2. **`u8(round(x))` is four plain instructions.** Rust calls `roundf` for each
   number on a baseline x86-64. All 4,294,967,296 `f32`s give what Rust gives.
3. **Small choices are not jumps.** `a ? b : c` and `&&` work out both sides if
   that is cheap and cannot fail.
4. **Every binary has two versions of itself**, and the first call picks.

Rust with the shifts, the clamping and the rounding written by hand, at equal
flags, is within 7% of Koji either way on the three loops tried.

## What it does not mean

These loops are a small part of a frame. mirin's profile is flat: no function in
it has over 20% of an update, and most of that is work these do not touch. Dashi
draws its title bars, buttons and cursors once and keeps them.
