# What Koji did for mirin

One kernel, `examples/paint-order.koji`, in place of the insides of sumi's
`BoundsTree`: the structure that says what is painted over what. 144 lines of
Koji, tests included, and about 120 of Rust around them, where there were about
425. The API and its tests are the same. It is an experiment on
a branch that was never published, `experiment/lang-kernels`, and not in mirin.

That branch still has what v0 made of the kernel, which was Rust. The language was
called Kome then, and the branch and the tag `v0` still say so. The two tables
below were measured with it. Koji writes machine code itself now, and mirin has
not been linked with that yet.

## The kernel alone

Recorded from the real host, then replayed against both. All 267,270 answers
were identical.

| Frames | sumi's tree | Koji | |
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

The design's first: nothing searches for a place to insert. The same tree written
in several ways, on the same frames, with the same 267,270 answers. Nanoseconds
an insert, median, on a Ryzen AI 9 HX 370:

| For any x86-64 | small updates | scrolling | everything | small scenes |
| --- | --- | --- | --- | --- |
| sumi's tree | 190 | 213 | 248 | 52 |
| Rust, an array of structs | 63 | 68 | 74 | 19 |
| Rust, columns, no `unsafe` | 58 | 62 | 72 | 26 |
| Rust, SSE2 intrinsics | 44 | 47 | 53 | 24 |
| Blood v0.0.19 | 62 | 66 | 75 | 31 |
| Koji v0, through Rust | 66 | 72 | 82 | 30 |
| **Koji** | 39 | 40 | 45 | 20 |

| For x86-64-v3 | small updates | scrolling | everything | small scenes |
| --- | --- | --- | --- | --- |
| Rust, an array of structs | 64 | 69 | 77 | 18 |
| Rust, SSE2 intrinsics | 42 | 46 | 50 | 22 |
| Blood v0.0.19 | 51 | 54 | 61 | 26 |
| **Koji** | 39 | 40 | 45 | 20 |

- Koji's two rows are one binary: it carries a version for v3 and picks it. Held
  to SSE2 it takes 46, 50, 55 and 24.
- The `.koji` is the same file in both Koji rows, 116 lines, 29 of them tests.
- Koji and Blood check integer overflow here, and the Rust ones do not.
- The intrinsics are four lanes wide on v3 too. Written again for eight they would
  be faster.
- On small scenes, with a few rects to a tree, plain structs win.
- Blood's baseline row is sometimes a quarter slower, from one start of the same
  program to the next. This is its better one.

What made the difference was `max(hit ? keys : 0)`. It read well and ran slowly:
each block waited for the one before to compare all its lanes, though most hit
nothing. Now the compiler asks first if any lane hit, and the processor guesses
that none did and goes on. In v0 that was `rustc`'s to decide.

The harness and the other versions were for this comparison and are not kept
here.

## Next

`Scene::replay_as_one` is about 11% of an update frame, and about half of that is
one loop reading bounds, order and kind out of 200-byte operations. Columns for
those three read 2 to 3 times faster in a micro-test at the run lengths mirin
has. It means changing how `PaintOperation`s are stored, in four files.
