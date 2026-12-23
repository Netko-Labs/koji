# Kome 米

A small language that reads like TypeScript, borrows from Python, and compiles
to plain Rust. Mirin is brewed from rice; this is the rice.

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
| Rust | the borrow checker, the crates, the optimizer. Kome does not reimplement them: its output is Rust |

## Use

```sh
cargo build --release
./target/release/kome run   examples/tour.kome
./target/release/kome test  examples/paint-order.kome
./target/release/kome check FILE.kome
./target/release/kome build FILE.kome     # FILE.rs, one file, no dependencies
```

`build` writes a normal Rust module. Commit it beside the `.kome` and the crate
that uses it needs no Kome to build. `rustc` has to be on the `PATH` for `run`,
`test` and `check`; its errors come back on `.kome` lines.

The language: [docs/language.md](docs/language.md). What it did for mirin:
[docs/mirin.md](docs/mirin.md).

## State

v0, an experiment. The two examples are all the Kome there is.

- One file at a time: no imports between `.kome` files.
- No function types: an arrow goes to `map`, `filter`, `sortBy` and the like, or
  to Rust, and not to a function of yours. No `async`, no inheritance.
- `import` reaches `std` and any crate `build`'s output is dropped into, but Kome
  does not know those types, so it checks nothing about them (Rust does).
- Lanes stop at 32, and that error still talks like Rust.
- No editor support. Name a file `.ts` for colours and ignore the red.
