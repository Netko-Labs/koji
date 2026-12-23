# Koji 麹

A small language that reads like TypeScript, borrows from Python, and compiles
to machine code on its own. Koji is the mold that turns rice into mirin; this one
turns text into programs.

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

And JSX, straight to a native window: no Bun, no JavaScript, no virtual DOM.

```tsx
import { Element } from 'std/ui'
import { run } from 'std/window'

class Counter {
  count: i32

  render(): Element {
    return (
      <view fill center gap={12} onPress={() => this.count += 1}>
        <text size={32}>{this.count}</text>
      </view>
    )
  }
}

function main() {
  run(new Counter(), title: 'Counter')
}
```

On a wall of 2500 cards a key press takes 0.008 ms to become a patch. React takes
6.45, or 0.32 with everything in `memo`. An applet for
[Dashi](https://github.com/Netko-Labs/dashiOS)'s menu bar, rewritten from React, takes
0.7 MB in place of 9.7. [docs/jsx.md](docs/jsx.md) has the rest, and where it does not
matter.

| From | What |
| --- | --- |
| TypeScript | the syntax: `type`, `'a' \| 'b'`, `class`, `T \| null` that narrows, `??`, `?.`, arrows, templates, JSX |
| Python | comprehensions, `0 <= i < n`, `xs[1:-1]`, `xs[-1]`, named arguments, `in`, NumPy-style array math |
| [Blood](https://github.com/anomalyco/blood) | parameters borrow by default, `mut` and `move` said on both sides of a call, no lifetimes, `soa`, tests in the file |
| Rust | the idea of ownership, checked by a checker of Koji's own |

No garbage collector, no runtime, no Rust in the output. The library is written
in Koji.

## Use

Needs `clang` (22 is what it has been tried with), and Rust to build the compiler.

```sh
cargo build --release
./target/release/koji run   examples/tour.koji
./target/release/koji test  examples/paint-order.koji
./target/release/koji check FILE.koji
./target/release/koji build FILE.koji          # a program
./target/release/koji build FILE.koji --lib    # libFILE.a and FILE.h, for C, C++, Rust...
```

What it writes runs on any x86-64 and is at its best on each: it carries two
versions and picks one. `--sanitize` finds memory mistakes while a program runs,
`--cpu native` is for this machine alone, and `--emit llvm` shows what LLVM is
given.

The language: [docs/language.md](docs/language.md). Windows:
[docs/jsx.md](docs/jsx.md). How it is made:
[docs/compiler.md](docs/compiler.md). What it did for mirin:
[docs/mirin.md](docs/mirin.md). Pixel loops, 2 to 12 times as fast as the Rust
that ships: [docs/pixels.md](docs/pixels.md).

## State

An experiment, x86-64 Linux the only place it has run.

- No debug information, no editor support. Name a file `.ts` for colours and
  ignore the red.
- No threads, no `async`, no inheritance. A function can be a parameter, and
  cannot be kept or given back.
- The library is small: text, numbers, arrays, maps, sets, files, time, JSON, other
  programs, and a window or an applet that mirin's host draws.
- `extern function` is trusted: what C does with a pointer is not checked.
- The compiler is Rust. Writing it in Koji is the test Koji has not taken.

## License

[MIT](LICENSE).
