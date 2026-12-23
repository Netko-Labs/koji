# What Kome did for mirin

One kernel, `examples/paint-order.kome`, in place of the insides of sumi's
`BoundsTree`: the structure that says what is painted over what. 144 lines of
Kome, tests included, and about 120 of Rust around them, where there were about
425. The API and its tests are the same. It lives on mirin's branch
`experiment/lang-kernels`, not on `main`.

## The kernel alone

Recorded from the real host, then replayed against both. All 267,270 answers
were identical.

| Frames | sumi's tree | Kome | |
| --- | --- | --- | --- |
| small updates | 188 ns an insert | 66 ns | 2.8x |
| scrolling | 211 ns | 72 ns | 2.9x |
| drawing everything | 245 ns | 82 ns | 3.0x |
| small scenes | 49 ns | 29 ns | 1.7x |

## The whole frame

`bench/stress.tsx`, 15,000 nodes, on the window's thread. Medians of four runs a
side, interleaved (two for the last row).

| | Instructions, before | after | | Frame time |
| --- | --- | --- | --- | --- |
| scroll | 13.38 M | 12.24 M | -8.5% | within noise |
| scroll across | 10.55 M | 9.93 M | -5.9% | within noise |
| select | 6.93 M | 6.85 M | -1.2% | within noise |
| type | 4.10 M | 4.09 M | -0.2% | within noise |
| select, nothing retained | 668 M | 653 M | -2.3% | 104.5 to 103.1 ms |

In a profile of every thread the tree was 1 to 2% of the samples. A part that
small cannot make a frame feel faster, however fast it gets.

`bench/layout-check.tsx --scene` finds no difference between the two hosts in
`scenes`, `grid`, `scroll` and `across`.

## Whose win it is

The design's: nothing searches for a place to insert. The same tree written in
five ways, on the same frames, with the same 267,270 answers. Nanoseconds an
insert, median, on a Ryzen AI 9 HX 370:

| | small updates | scrolling | everything | small scenes |
| --- | --- | --- | --- | --- |
| sumi's tree | 191 | 215 | 249 | 51 |
| Rust, an array of structs | 60 | 66 | 72 | 18 |
| Rust, columns, no `unsafe` | 58 | 62 | 72 | 27 |
| Rust, SSE2 intrinsics | 44 | 48 | 54 | 24 |
| Kome, as it is | 66 | 72 | 82 | 30 |
| Kome, one line changed | 48 | 53 | 59 | 25 |
| Blood v0.0.19 | 63 | 66 | 75 | 31 |
| Blood, for x86-64-v3 | 50 | 54 | 60 | 26 |

All but the last are for baseline x86-64. Blood targets v3 unless told not to,
and checks integer overflow, which the others do not. v3 moves the others by a
few percent.

So the kernel as it is loses to plain Rust. The line is `max(hit ? keys : 0)`,
which reads well and compiles badly: baseline x86-64 has no instruction for the
largest of unsigned lanes. `for (const lane of hit) best = max(best, keys[lane])`
is the fast way to say it, until the compiler knows better.

The harness and the other four versions were for this comparison and are not kept
here.

## Next

`Scene::replay_as_one` is about 11% of an update frame, and about half of that is
one loop reading bounds, order and kind out of 200-byte operations. Columns for
those three read 2 to 3 times faster in a micro-test at the run lengths mirin
has. It means changing how `PaintOperation`s are stored, in four files.
