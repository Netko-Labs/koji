# The language

Every block here is compiled and run by `cargo test`.

## Values

`const` is a view of something. `let` is yours to change, and assigning an
existing thing to it copies, as it looks like it does. Whole-number constants
have no size until something needs one.

```koji
test 'values' {
  const width = 8            // no size yet
  let total: u32 = 0
  total += width
  const name = 'Koji'
  const line = `${name}: ${total}`
  assert line == 'Koji: 8'
}
```

Numbers are `u8 u16 u32 u64 usize i8 i16 i32 i64 isize f32 f64`, and `number` is
`f64`. Convert by calling: `u32(x)`.

What does not fit stops the program and says where, optimized or not: a sum, a
conversion, an index, a division by 0. Wrapping has names of its own.

```koji
test 'numbers' {
  const top = u8.MAX
  assert top.wrapAdd(2) == 1
  assert u8.wrap(u32(0x1ff)) == 255
  assert (2.0).toFixed(1) == '2.0' && string(0.1 + 0.2) == '0.30000000000000004'
  const read: u32 | null = '12'.parse()
  assert read == 12
}
```

A condition is a `bool`. There is no truthiness, `==` never converts, and `===`
means the same thing for your fingers' sake.

## Types

```koji
type Point = { x: f32, y: f32 = 0 }
type Kind = 'quad' | 'path' | 'glyph'
type Shape = Circle { r: f32 } | Rect { w: f32, h: f32 }

function area(shape: Shape): f32 {
  return match (shape) {
    Circle { r } => 3 * r * r,
    Rect { w, h } if w == h => w * w,
    Rect { w, h } => w * h,
  }
}

test 'types' {
  const p: Point = { x: 1 }
  assert p.y == 0
  assert area(Rect({ w: 2, h: 3 })) == 6

  const { x, y: height } = p
  assert x > height

  const kind: Kind = 'path'
  assert kind > 'quad'       // ordered as written
}
```

`match` has to cover everything, and a pattern can be a constant. `T | null` is the only null there is, and it
narrows:

```koji
function first(xs: u32[]): u32 | null {
  return xs.at(0)
}

test 'null' {
  const x = first([4, 5])
  if (x != null) assert x + 1 == 5
  assert (first([]) ?? 9) == 9

  let stack: u32[] = [1, 2, 3]
  let sum: u32 = 0
  while (const top = stack.pop()) sum += top
  assert sum == 6
}
```

## Who owns what

A parameter is borrowed. A function that changes or keeps what it is given says
`mut` or `move`, and so does the call, so nothing happens to your value that
you cannot see where you called.

```koji
type Song = { title: string, plays: u32 }

function hear(mut song: Song, times: u32 = 1) {
  song.plays += times
}

function shelve(move song: Song, mut shelf: Song[]) {
  shelf.push(move song)
}

test 'ownership' {
  let song: Song = { title: 'Umeshu', plays: 0 }
  let shelf: Song[] = []
  hear(mut song, times: 3)
  shelve(move song, mut shelf)
  assert shelf[0].plays == 3
}
```

Koji checks it. Using `song` after the `move`, or pushing to an array while a
loop reads it, is an error on that line:

```
error: `xs` changes here while something still looks at it
  --> bad.koji:4
   |   xs.clear()
   = help: line 3 looks at `xs[...]`, and line 5 still needs that: do one after the other, or `.clone()`
```

There is no lifetime syntax. A function gives back something of its own or a
`view` of what it was lent, a method a `view` of `this`, and nothing that lasts
can keep one. A choice between two views is a view, whether `?:`, `??` or `match`
makes it, and a literal can always be looked at: `return name ?? 'nobody'`.
`replace(mut slot, other)` takes something out of what is only
borrowed.

```koji
type Song = { title: string, plays: u32 }

function best(songs: Song[]): view Song {
  let at: usize = 0
  for (const [i, song] of songs.entries()) {
    if (song.plays > songs[at].plays) at = i
  }
  return songs[at]
}

test 'views' {
  let songs: Song[] = [{ title: 'Umeshu', plays: 2 }, { title: 'Mirin', plays: 5 }]
  assert best(songs).title == 'Mirin'
  const old = replace(mut songs[0].title, 'Amazake')
  assert old == 'Umeshu' && songs[0].title == 'Amazake'
}
```

## Loops, slices, comprehensions

```koji
test 'python was right about these' {
  const xs: u32[] = [5, 1, 4, 2, 3]
  assert xs[-1] == 3
  assert xs[1:3].length == 2
  assert 0 < xs[0] <= 5
  assert 4 in xs

  const squares = [x * x for x of xs if x > 2]
  assert squares == [25, 16, 9]
  assert sum(x * 2 for x of xs) == 30

  // One loop and one array, however long the chain.
  const odd = xs.filter(x => x % 2 == 1).map(x => x * 10)
  assert odd == [50, 10, 30]

  let seen: usize = 0
  for (const [i, x] of xs.entries()) {
    if (x == 4) seen = i
  }
  for (const i of 0..3) seen += i
  assert seen == 5
}
```

`for (mut x of xs)` edits in place, and `for (mut x of xs[a:b])` part of it.

## Classes

Fields, defaults, methods. Whether a method changes `this` is read from its
body. A class with `next(): T | null` goes in a `for`. There is no inheritance.

```koji
class Counter {
  seen: Map<string, u32>
  total: usize = 0

  add(word: string) {
    this.seen.set(word.clone(), (this.seen.get(word) ?? 0) + 1)
    this.total += 1
  }

  of(word: string): u32 {
    return this.seen.get(word) ?? 0
  }
}

test 'classes' {
  let words = new Counter()
  for (const word of ['a', 'b', 'a']) words.add(word)
  assert words.of('a') == 2
  assert words.total == 3
}
```

## Generics

`extends` says what a type has to be able to do: `Eq`, `Ord`, `Hash`, `Number`,
`Show` or `Copy`. Types of yours can do the first three and `Show` if all that
is in them can, and a method called `equals`, `compare`, `hash` or `toString`
says it another way. A parameter can be a function, and `(mut out: string) => void`
is one that changes what it is lent. Each call is compiled for what it is given.

```koji
function countOf<T extends Eq>(xs: T[], it: T): usize {
  let n: usize = 0
  for (const x of xs) {
    if (x == it) n += 1
  }
  return n
}

function each<T, R>(xs: T[], f: (x: T) => R): R[] {
  let all: R[] = []
  for (const x of xs) all.push(f(x))
  return all
}

test 'generics' {
  const xs: u32[] = [1, 2, 1]
  assert countOf(xs, 1) == 2
  assert each(xs, x => `${x}!`) == ['1!', '2!', '1!']
}
```

## Failing

```koji
function parse(text: string): u32 throws string {
  if (text.length == 0) throw 'nothing to parse'
  return text.parse() ?? 0
}

function double(text: string): u32 throws string {
  return try parse(text) * 2
}

test 'failing' {
  assert (double('21') ?? 0) == 42
  assert (double('') ?? 7) == 7
}
```

`try` passes the failure on; `??` answers it.

## Lanes

A number type with a length is that many numbers side by side in a SIMD
register. Arithmetic is per lane, a single number goes to every lane, comparing
gives a mask, and `?:` on a mask picks per lane. `min`, `max`, `sum`, `any`,
`all` and `count` bring lanes back to one value.

```koji
function clampAll(xs: f32[8], top: f32): f32 {
  const over = xs > top
  const held = over ? top : xs
  return max(held)
}

test 'lanes' {
  const xs: f32[8] = [1, 9, 3, 4, 5, 6, 7, 8]
  assert clampAll(xs, 6.5) == 6.5
  assert count(xs > 6) == 3

  let at: usize = 0
  for (const lane of xs > 6) at += usize(lane)
  assert at == 1 + 6 + 7
}
```

`f32[N][]` is an array of those. A mask is not a condition: say `any` or `all`.
At most 64 lanes.

`max(hit ? keys : 0)` looks at the lanes only if some of them hit.

## `soa`

`Box[8]` is eight boxes. `soa Box[8]` is a column of eight for each field, and
reads the same: `boxes[i]` is a box, `boxes.x0` is the column.

```koji
type Box = { x0: f32, x1: f32 }

function hits(boxes: soa Box[8], x: f32): usize {
  return count(boxes.x0 <= x && boxes.x1 > x)
}

test 'columns' {
  let boxes: soa Box[8] = { x0: 0, x1: 0 }
  boxes[3] = { x0: 2, x1: 5 }
  assert hits(boxes, 4) == 1
  assert boxes[3].x1 == 5
}
```

## Files

`import { a, b as c } from './other'` reaches what another file marks `export`.
Arrays, text, `Map`, `Set` and mathematics are there without asking. The rest of
the library is imported:

| | |
| --- | --- |
| `std/fs` | `readText`, `readBytes`, `writeText`, and the `names` in a folder |
| `std/env` | `env(name)`, `setEnv` |
| `std/time` | `now()` and `sleep(millis)` |
| `std/lines` | a pipe or a socket, a line at a time |
| `std/process` | another program, and a pipe each way |
| `std/json` | `Json.of(text)` to look in, `quote(text)` to write |
| `std/ui`, `std/window`, `std/applet` | [jsx.md](jsx.md) |

```koji
import { readText } from 'std/fs'
import { Json } from 'std/json'

test 'files' {
  assert (readText('/nowhere') ?? 'nothing') == 'nothing'
  const fans = Json.of('{"fans": [{"rpm": 2900}]}')
  assert fans.number('fans.0.rpm') == 2900 && !fans.has('fans.1')
}
```

## Elements

A function that gives an `Element` shows something in a window, in JSX:
[jsx.md](jsx.md).

## C

`extern function` is a function of C's. An array or a string goes as where its
bytes are, so say how many there are too. Nobody checks what is on the other
side.

```koji
extern function abs(n: i32): i32
extern function memchr(bytes: u8[], byte: i32, count: usize): u64

test 'c' {
  const text = 'rice'.bytes()
  assert abs(-3) == 3
  assert memchr(text, 99, text.length) != 0     // 99 is a c
}
```

The other way, `koji build FILE.koji --lib` writes a static library and a header.
`export` decides what is in it: numbers go as they are, plain types as structs,
arrays and strings as a pointer and a length, and a class as a handle with a
`_new` and a `_free`. With `-o libFILE.so` it is a shared one.

C can come along, too: `import './rim.c'` compiles that file into the program, and
`import 'pkg:vulkan'` links what `pkg-config` knows by that name.
