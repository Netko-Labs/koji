# Kome 米

A small language that reads like TypeScript, borrows from Python, and compiles
to machine code on its own. Mirin is brewed from rice; this is the rice.

```ts
type Kind = 'quad' | 'path' | 'glyph'
type Box = { x0: f32, y0: f32, x1: f32, y1: f32 }
type Block = { boxes: soa Box[8], keys: u32[8] }

// Eight boxes at a time. No intrinsics, no unsafe, no lifetimes.
function highest(block: Block, q: Box): u32 {
  const { boxes, keys } = block
  const hit = boxes.x0 < q.x1 && boxes.x1 > q.x0 && boxes.y0 < q.y1 && boxes.y1 > q.y0
  return max(hit ? keys : 0)
}
```

| From | What |
| --- | --- |
| TypeScript | the syntax: `type`, `'a' \| 'b'`, `class`, `T \| null` that narrows, `??`, `?.`, arrows, templates |
| Python | comprehensions, `0 <= i < n`, `xs[1:-1]`, `xs[-1]`, named arguments, `in`, NumPy-style array math |
| [Blood](https://github.com/anomalyco/blood) | parameters borrow by default, `mut` and `move` said on both sides of a call, no lifetimes, `soa`, tests in the file |
| Rust | the idea of ownership, checked by a checker of Kome's own |

No garbage collector, no runtime, no Rust in the output. The library is written
in Kome.

## Use

Needs `clang` (22 is what it has been tried with), and Rust to build the compiler.

```sh
cargo build --release
./target/release/kome run   examples/tour.kome
./target/release/kome test  examples/paint-order.kome
./target/release/kome check FILE.kome
./target/release/kome build FILE.kome          # a program
./target/release/kome build FILE.kome --lib    # libFILE.a and FILE.h, for C, C++, Rust...
```

`--sanitize` finds memory mistakes while a program runs, `--cpu native` uses all
of this machine, and `--emit llvm` shows what LLVM is given.

The language: [docs/language.md](docs/language.md). How it is made:
[docs/compiler.md](docs/compiler.md). What it did for mirin:
[docs/mirin.md](docs/mirin.md).

## State

An experiment, x86-64 Linux the only place it has run.

- No debug information, no editor support. Name a file `.ts` for colours and
  ignore the red.
- No threads, no `async`, no inheritance. A function can be a parameter, and
  cannot be kept or given back.
- The library is small: text, numbers, arrays, maps, sets, files, time.
- `extern function` is trusted: what C does with a pointer is not checked.
- The compiler is Rust. Writing it in Kome is the test Kome has not taken.
