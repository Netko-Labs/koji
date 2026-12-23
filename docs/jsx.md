# JSX

A window of [mirin](https://github.com/Netko-Labs/mirin)'s, written like React and
compiled to machine code. No JavaScript runs, and no tree of elements is made.

```koji
import { Element } from 'std/ui'
import { run } from 'std/window'

class Counter {
  count: i32

  render(): Element {
    return (
      <view fill center gap={12} background="#09090b">
        <text size={32} color="#f4f4f5">{this.count}</text>
        <Button text="More" onPress={() => this.count += 1} />
        {this.count != 0 && <Button text="Start over" onPress={() => this.count = 0} />}
      </view>
    )
  }
}

function Button(text: string, onPress: () => void): Element {
  return (
    <view padding={8} cornerRadius={6} background="#27272a" onPress={onPress}>
      <text color="#f4f4f5">{text}</text>
    </view>
  )
}

function main() {
  run(new Counter(), title: 'Counter')
}
```

It needs mirin's `mirin-metal-host` on the `PATH`: the program that draws.

## What is as in React

- `{cond ? <a/> : <b/>}`, `{cond && <a/>}`, `{xs.map((x, i) => <a/>)}`, `<>…</>`,
  `key`, `children`, `{/* … */}`, and how text is trimmed.
- A component is a function with a capital that gives an `Element`. Its props are
  its parameters, by name.

## What is not

- **State is fields.** `this.count += 1`. There are no hooks, no setters, and no
  arrays of dependencies.
- **Nothing to memoize.** The compiler numbers all that goes into a component that
  is one tag, and skips it while that stays the same. Not if a list goes into it: a
  list can be longer than what it shows.
- **Props are checked** when it compiles, against `std/tags.koji`: names, types,
  words and colours. mirin's host drops a line with one wrong name in it.
- **A list to change in** says so: `xs.map((mut card) => card.render())`.
- **A handler that takes its own row out** is fine: `onRemove={() => this.rows.remove(i)}`.
- **Text goes in `<text>`**, and an element stays where it is written: to name one,
  write a function.
- What is shown hangs on the app alone. A `now()` in a `render` is not looked at
  again when time passes: that is what `onTick` is for.
- **A field shows what the app says.** `onChange={text => this.name = text.trim()}`
  is enough: what the app does not take leaves the field too.

## Timers, and files

A timer is written on an element, and is there as long as that is. Nothing to
start, and nothing to clear.

```koji
import { Element } from 'std/ui'

class Egg {
  left: u32 = 180
  on: bool

  render(): Element {
    return (
      <view
        every={this.on ? 1000 : null}
        onTick={() => this.tick()}
        onPress={() => this.on = !this.on && this.left > 0}
      >
        <text tabular>{this.left / 60}:{`${this.left % 60}`.padStart(2, '0')}</text>
      </view>
    )
  }

  private tick() {
    this.left -= 1
    this.on = this.left > 0
  }
}
```

- `every` is in milliseconds, and keeps its beat however long a tick takes. Beats
  that were slept through are not made up for. `null` and `0` are never.
- `file={pipe} onReady={() => …}` is the same for a pipe, a socket or anything else
  that is read: `onReady` runs whenever there is more. Read it there, `Lines` from
  `std/lines` does it a line at a time, or it runs again at once.

## What it is written out as

```ts
function Button(text: string, mut onPress: [] | null, mut ui: Ui) {
  if (ui.same(7, inputs(text))) return            // skip all of it
  const s = ui.open(7, 0)                         // find it in what the host has
  if (s == NEWS) ui.patch.head('{"type":"view","props":{"padding":8,…')
  if (s == HEARD) {                               // the event is for this one
    if (ui.event.type == 'press') onPress = []
    return
  }
  …
}
```

- `Ui` keeps one flat list of what the host has: a number for the place in the
  source and the key, a number for all it says, and where it ends. While nothing
  moves it only compares. What differs is written to the patch at once.
- An event is answered by showing the app again up to the element it is for, past
  everything that is not around it, and running the handler there. So a handler is
  never kept, and never old.
- What is typed while the app writes in the same field is not lost: each says which
  text it wrote over, and the host types it again over the new one ("Two writers"
  in mirin's `docs/metal.md`).
- Rows that changed places move as little as it takes: the longest run still in
  order stays.

## Against React

mirin's stress bench, `examples/dashboard.koji`, tag for tag: 2500 cards, 15,000
elements. From an event to the patch, medians, on a Ryzen with Zen 5 cores:

| | React, as written | React, with `memo` | Koji |
| --- | --- | --- | --- |
| type a letter | 6.45 ms | 0.32 ms | **0.008 ms** |
| grow the banner | 6.37 ms | 0.32 ms | **0.008 ms** |
| select a card | 0.02 ms | 0.02 ms | **0.008 ms** |
| change the layout | 21.7 ms | | **0.33 ms** |
| the first tree | 16 ms | | **0.35 ms** |
| start to first tree | 57 ms | | **5 ms** |
| memory of the app | 72 MB | | **4 MB** |

Koji's times include reading the event's JSON, and React's do not. Both were driven
through the same nine events in mirin's real host: not one pixel differed.

The host is still mirin's, in Rust, and takes 0.4 to 1.8 ms a frame here. So a
letter goes from about 8 ms to about 2, and next to an app that already memoizes
the difference is small.

```sh
koji run bench/dashboard/dashboard.koji          # here
bun packages/mirin-metal/bench/driver.tsx --stress   # in mirin
```

## Not there yet

- No network of its own. A socket of yours can go in `file`.
- `<view>`, `<text>`, `<input>`, `<svg>` and `<image>`. No long lists that draw only
  what is seen, no grids, no drag and drop, nothing for screen readers.
- `onPress`, `onHover`, `onContextMenu`, `onChange`, `onSubmit` and `onKey`.
