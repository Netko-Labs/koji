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
| `touch.koji`, `field.koji` | the pointer, the keyboard, scrolling, typing |
| `engine.koji`, `host.koji` | all of it together, and the program that a driver starts |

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
- Nothing is dropped silently: a prop the engine has no answer to is said once on stderr.
