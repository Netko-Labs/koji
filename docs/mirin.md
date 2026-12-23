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

The design's, mostly: nothing searches for a place to insert, and eight bounds
are tested at once from columns. The same design written by hand in Rust would
be as fast, since that is what Kome compiles to. What the language adds is that
`soa Rect[8]` and `rects.x0 < q.x1` are all it takes to write it.

## Next

`Scene::replay_as_one` is about 11% of an update frame, and about half of that is
one loop reading bounds, order and kind out of 200-byte operations. Columns for
those three read 2 to 3 times faster in a micro-test at the run lengths mirin
has. It means changing how `PaintOperation`s are stored, in four files.
