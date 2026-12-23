# The compiler

```mermaid
flowchart LR
  A[.koji] --> B[parser] --> J[jsx] --> C[checker] --> D[hir] --> E[own] --> F[llvm] --> G[LLVM text] --> H[clang] --> I[program or .a + .h]
```

| Folder | What it does |
| --- | --- |
| `src/lexer`, `src/parser` | text to words, words to syntax |
| `src/jsx` | JSX to ordinary syntax: calls that say what is shown ([jsx.md](jsx.md)). Nothing after it knows of elements |
| `src/check` | names, types, generics, `match`, and every shortcut written out. Leaves `hir`: all types known, and each use of a place says if it copies, moves, clones or borrows |
| `src/own` | who owns what. Reads `hir`, changes nothing |
| `src/llvm` | `hir` to LLVM's text |
| `std` | the library, in Koji |

## Ownership

A function becomes a graph of what it does to places: looks, changes, lends,
moves, ends. Two passes go over it: forward, for who has which loans and what was
moved, and backward, for who will still be asked. A change is refused where
somebody who will be asked again has a loan that meets it. Arguments lent with
`mut` count as changed when the call starts, so `xs.push(xs.length)` is fine.

`std` is trusted with one thing: moving elements out of a list, and filling the
hole.

## Memory

- A string or an array is three words: where, how many, room for how many. Room
  for 0 means that it is not its own to free: a literal, a slice, a view, or
  something moved out.
- Moving writes zeros where the value was. So everything is freed at the end of
  its scope, whichever way that was reached, and freeing zeros does nothing.
  There are no flags, and LLVM removes what it can see is empty.
- Views are pointers marked `noalias`, which the ownership pass has earned.

## Speed

LLVM makes lanes of a loop if it is handed the right loop. So:

- A struct of small whole numbers moves as one word (`src/llvm/words.rs`).
- A float becomes a small number with a clamp and a cut, and `round` in front of
  that is half a step more, never a call (`src/llvm/convert.rs`).
- `? :`, `&&` and `||` compute both sides when that is cheap and cannot end the
  program (`src/llvm/choices.rs`).
- `koji build` compiles all of it twice, for any x86-64 and for x86-64-v3. Each
  way in goes through a pointer that its first call sets, by `cpuid`
  (`src/cpus.rs`). `--cpu NAME` makes one version only.

What that comes to is in [pixels.md](pixels.md).

## What is not ours

LLVM optimizes and writes the machine code, `clang` drives it and links, and the
library stands on libc. The compiler is written in Rust; its output has none.

## Tests

`tests/cases/*.koji` are programs, with `// !` and the complaint on the line that
is wrong. Those that are right run twice: optimized, and with `--sanitize`, which
finds memory mistakes and leaks. Floats are compared with Rust's, printed and
read, bit by bit.

`tests/ui.rs` shows an app that changes at random, 3000 times over, to a stand-in as
strict as mirin's host, and compares what the changes add up to with the whole.
