# The engine

Draws what an app shows, in place of `mirin-metal-host`: a window, flexbox, words and a GPU, in Koji with a
rim of C. An experiment, to find out what is left of a frame when there is no Rust and no pipe in it.

```mermaid
flowchart LR
  D[driver: React in Bun, or an app in Koji] -- lines or calls --> R[read] --> T[(tree)]
  T --> F[flex] --> P[paint] --> G[rim: GPU]
  W[rim: window] --> H[touch, field] --> T
  H -- events --> D
```

| File | What it does |
| --- | --- |
| `rim/rim.h`, `rim.koji` | what only C can reach: Wayland, Vulkan, FreeType, HarfBuzz |
| `look.koji` | the props of an element, read once and shared by all that say the same |
| `tree.koji` | what is shown, a column for each thing known of an element |
| `read.koji` | mirin's lines, a whole tree or a patch, into the tree |
| `flex.koji` | where everything goes |
| `type.koji` | words: their room and their shapes, kept |
| `paint.koji` | the tree as shapes on the GPU, which stay there |
| `touch.koji`, `touch/` | the pointer, scrolling, scroll bars, who has the keyboard (`stops.koji`: Tab, groups, traps) |
| `field.koji`, `field/` | typing: keys, words, the caret's place, and the driver's text and somebody's put together (`rebase.koji`) |
| `tell.koji` | what a driver hears, as a value and as mirin's line |
| `engine.koji` | all of it together, without stdin and stdout: what an app in Koji can have inside itself |
| `window.koji` | the loop around an engine: sleep, take in what happened, draw. Both of the next two stand on it |
| `host.koji`, `host/` | the program that a driver starts: lines in (`pipe.koji`), what they ask (`orders.koji`), events out |
| `run.koji` | an app in Koji with the engine inside it: `run(move app)`, as `std/window` does with a host |

## What makes it quick

- **An element is a place in columns**, not a struct with everything in it. A pass reads the columns it needs.
- **A look is shared.** 2500 cards have about six. A driver's props are the same bytes for the same look, so
  they are recognised by those bytes and not read again.
- **Words are set once.** A run is found by its text and style.
- **Shapes stay on the GPU.** A frame sends the ones that changed. What scrolls moves by an offset, and only
  the shapes in sight are drawn.
- **Work follows `tree.state`.** Whoever changes an element marks it, and nothing else is looked at.

## Rules between the parts

- `rim.koji` and `rim.h` say the same, and change together.
- Sizes and places are logical pixels in `f32` up to `paint.koji` and `type.koji`, which make device pixels.
- Colours are `0xAABBGGRR`.
- Shapes lie in the order they are painted in. A view that scrolls is a layer of its own: a `Draw` with an
  offset and a cut.
- `flex.koji` does what taffy does in mirin's host, and leaves fractions as they are. `paint.koji` rounds as
  taffy does: a corner is its parent's and the rounded way to it, a size is between two rounded edges.
- What is hovered, pressed or typed in is marked with `PAINT` by whoever changes it.
- Nothing is dropped silently: a prop the engine has no answer to is said once on stderr.

## From lines to shapes

- **read** knows a look by its bytes (`read/heads.koji`): it hashes them in wide steps, and reads the props only the
  first time. A patch that makes no sense is taken back step by step, and the driver is asked for everything.
- **flex** measures from the inside out and places from the outside in. An element that is not marked and gets the
  size it had is left alone, with all that is in it. `flex/mirin.koji` has trees with the places mirin gave them.
- **paint** has a layer (`paint/sheets.koji`) for the window, for each view that scrolls or cuts something off, and for
  the inside of each input. Of a layer only what is in sight is written, and more in the direction somebody scrolls
  in. An element that changed is written where it was if it still fits there (`Pen.again`). Else its layer is
  written anew. Then the text that grew keeps room for more.
- `paint/tests.koji` changes random trees and compares each frame with one painted from nothing.
- `koji run engine/bench.koji` says what each step costs without a GPU, in µs and instructions.

Where it differs from mirin on purpose: a row shrinks to fit as CSS says where taffy lets it stick out (auto margins,
`absolute`), and gaps count once with flex factors under 1. Known to differ: a column that wraps does not grow with its lines.

## From a hand to a frame

- **One frame for one action.** What a key or a click changes by itself (the letter, the pressed colour) is there at once,
  and the driver is told. `host.koji` then takes what is on stdin and waits a moment for an answer that is on its way,
  so that both are in the same frame. Nothing is drawn if nothing is marked.
- **What is under the pointer** is found from the front to the back, through cuts and scrolled views, and a row that the
  pointer is not in is passed over with all in it. All of them hear it, up to the first with `occlude`.
- **Hover, pressed colours and scrolling** need no driver. A wheel goes to the deepest view that can still move.
- **A field belongs to two writers.** A `change` says which text it was made on. If the driver's answer was made on an older
  one, what was typed since is done to it again.
- A caret that blinks is the only thing that wakes a window where nothing happens.

## No answer yet

- **Elements**: `svg` keeps its room and is not drawn. `image`, `dots`, `canvas`, `embed` and `textgrid` are not there.
- **Views**: `grid` with all that belongs to it, `transitionMs`, `heightTransitionMs`, `pulse`, `material`, `materialTint`, `cursor`,
  `pressOnRelease`, `passRightPress`, `pointerHover`, `scrollThrottle`, `dragFiles`, `onDrop`, `dragRegion`, `focusRingShown`,
  `keepsFocus`, `onAccessAction`, `nativeId`. Of `access` only `selected` and `checked` are read, for the arrows in a group:
  a screen reader hears nothing.
- **Fields**: `focusNextOnSubmit`, `insertTab`, `shiftTabKey`, `tabSize`, `selection`, `onSelection`, `selectionTextColor`, `runs`,
  `highlights`, `lineNumbers`, and input methods (IME).
- **Events**: `appearance`, `visibility`, `chrome`, `glass`, `settled`, `drop`, `dragend`, `selection`, `runpress`, `imageerror`,
  `accessaction`, and all of the desktop, the menus and the tray.
- **Orders**: all but `scrollTo`, `scrollIntoView`, `focus`, `blur` and `edit`.
