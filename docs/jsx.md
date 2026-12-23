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
- **Two tags in the source are two elements**, even where React sees one:
  `on ? <view a /> : <view b />` takes one away and makes the other, and the focus goes
  with it. Write one tag with `width={on ? null : 0}` if it is to stay.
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

## An applet in Dashi

An item in the menu bar of [Dashi](https://github.com/Netko-Labs/dashiOS), its menu,
and a popover under it. No Bun runs for it.

```koji
import { Item, Shell, applet } from 'std/applet'
import { Element } from 'std/ui'

const MANIFEST = `{
  "id": "dev.example.tea", "name": "Tea", "version": "0.1.0", "dashi": ">=0.5",
  "entry": "main.tsx", "summary": "Counts cups.", "author": { "name": "You" }
}`

class Tea {
  shell: Shell
  cups: u32

  item(): Item {
    return {
      title: 'Tea',
      label: `${this.cups}`,
      menu: [{ id: 'none', label: 'Start over', enabled: this.cups > 0 }],
      width: 200,
      height: 60,
    }
  }

  select(id: string) {
    if (id == 'none') this.cups = 0
  }

  render(): Element {
    return (
      <view flex={1} center background="#16161c" cornerRadius={14} onPress={() => this.cups += 1}>
        <text color="#ffffff">One more</text>
      </view>
    )
  }
}

function main() {
  applet(new Tea(), MANIFEST)
}
```

- `shell.open` is whether the popover is there: change it to close or open it.
  `shell.power` is Dashi's power mode and `shell.pick(mode)` asks for another, with
  `"permissions": ["power.mode"]` in the manifest.
- It renders while the popover is closed too, so its timers go on.
- `entry` is only there because Dashi wants one. Dashi's sandbox starts an applet with
  Bun, so this one runs from a terminal and **cannot be installed from the store**.
- No submenus, no controls in Control Center, no windows.

`examples/asus` is the popover of Netko's ASUS Control 0.3.1, rewritten. Both were
driven through the same 29 steps with the mouse and the keyboard, against Dashi's own
applet server, mirin's host and a made-up laptop: the same calls to the hardware, and
not one pixel differed. On the Ryzen above:

| | in React, on Bun | in Koji |
| --- | --- | --- |
| start to an item in the bar | 25 ms | **1 ms** |
| memory of its own | 9.7 MB | **0.7 MB** |
| at rest, of each second | 3.5 ms | **0.9 ms** |
| what is shipped | 877 KB, and Bun | **392 KB** |

mirin's host, which draws the popover, is the same for both and not counted.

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
  what is seen, no grids, no drag and drop between elements.
- `onPress`, `onHover`, `onPointer`, `onContextMenu`, `onChange`, `onSubmit`, `onKey` and
  `onWindowKey`.
- `role`, `label` and the states of an element are told to a screen reader. None has
  been tried.
