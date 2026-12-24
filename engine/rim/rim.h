// The rim of the engine: what Koji cannot reach on its own, because it is spoken in C. `engine/rim.koji`
// is this file from the other side, and the two say the same. One thread calls all of it, and none of it
// calls back.
#pragma once
#include <stddef.h>
#include <stdint.h>

// ---- window.c: Wayland and the keyboard ----

enum {
  RIM_NOTHING,
  RIM_SIZE,     // x, y: width and height in logical pixels. scale: device pixels in one of those
  RIM_MOVE,     // x, y: where the pointer is, logical pixels from the corner of the content
  RIM_LEAVE,    // the pointer is elsewhere
  RIM_DOWN,     // key: 1 left, 2 right, 3 middle. x, y as in RIM_MOVE
  RIM_UP,
  RIM_WHEEL,    // x, y: how far to scroll, logical pixels. Down and right are positive
  RIM_KEY,      // key: the keysym. rim_text has what it types. Held keys say it again
  RIM_FOCUS,    // key: 1 the window has the keyboard, 0 it has not
  RIM_CLOSE,    // somebody wants it closed
  RIM_PASTE,    // what rim_paste asked for is there: rim_text has it, all of it
};

// RIM_REPEAT: of a RIM_KEY, that the key was down already.
enum { RIM_SHIFT = 1, RIM_CTRL = 2, RIM_ALT = 4, RIM_LOGO = 8, RIM_REPEAT = 16 };

typedef struct {
  uint32_t what, key, mods, millis;
  float x, y, scale;
} RimEvent;

// Opens the window and what draws in it. `title` and `app` end with a 0. The first RIM_SIZE is there to read
// when this is back. 0, or -1 after saying why on stderr. The GPU is still being made ready then, on the side: if
// that fails, `rim_draw` is -1, and `rim_wait` after it. What else a program needs to start, it does before its first shape or letter.
int32_t rim_open(const uint8_t *title, const uint8_t *app, uint32_t width, uint32_t height);
void rim_close(void);
// Sleeps until the compositor says something, one of `files` has something to read (`ready` says which), a
// frame may be drawn that `rim_ready` refused, or `millis` are over (-1: never). -1 once the compositor or the GPU is gone.
int32_t rim_wait(const int32_t *files, uint8_t *ready, size_t count, int32_t millis);
// The next thing that happened, if anything did: 1, or 0 for nothing.
int32_t rim_event(RimEvent *event);
// What the last RIM_KEY typed, as UTF-8. How many bytes there are, which can be more than `room`.
size_t rim_text(uint8_t *into, size_t room);
// The clipboard. Pasting does not wait: a RIM_PASTE follows, or nothing if there is no text to have.
void rim_copy(const uint8_t *text, size_t length);
void rim_paste(void);
// 0 arrow, 1 hand, 2 text.
void rim_cursor(uint32_t shape);

// ---- gpu.c: Vulkan ----

enum { SHAPE_BOX, SHAPE_GLYPH, SHAPE_SHADOW };

// One thing drawn. Device pixels, from the corner of whatever it scrolls with.
typedef struct {
  float x, y, w, h;
  uint32_t fill;     // 0xAABBGGRR, not premultiplied. Of a glyph, its colour
  uint32_t edge;     // the border's colour
  float radius;      // of the corners
  float border;      // how wide, inside w and h. Of a shadow, its blur, which spreads outside of w and h
  // Where a glyph is in the atlas. A shadow can be cut out of what casts it: `edge` is how large that is, width |
  // height << 16, and u, v (as int16_t) where it is from x, y. With an `edge` of 0 nothing is cut out.
  uint16_t u, v;
  uint32_t kind;
} Shape;

// Shapes that move together and are cut off together.
typedef struct {
  uint32_t first, count;
  float dx, dy;                    // added to where each is
  float left, top, right, bottom;  // nothing is drawn outside of this
  float radius;                    // of the corners of that
  float opacity;
} Draw;

// Whether a frame drawn now would be shown: 0 while the last one waits for the display.
int32_t rim_ready(void);
// Puts shapes in the GPU's list from `first` on. They stay there until others take their place.
void rim_shapes(uint32_t first, const Shape *shapes, size_t count);
// Puts coverage in the atlas, `w` bytes a row. It is ATLAS by ATLAS.
#define ATLAS 2048
void rim_glyph(uint32_t x, uint32_t y, uint32_t w, uint32_t h, const uint8_t *coverage);
// Draws a frame, in order, over `background`. Paints only what is not as in the last one, and if that is nothing
// there is no frame.
int32_t rim_draw(const Draw *draws, size_t count, uint32_t background);

// ---- type.c: FreeType, HarfBuzz and fontconfig ----

typedef struct {
  uint32_t glyph;      // 0: the font has not got it
  uint32_t at;         // the byte of the text that it begins at
  float advance, x, y; // in ems. x and y are where it is drawn from the pen, up is positive
} Glyph;

typedef struct {
  int32_t left, top;   // from the pen to the corner of the coverage. Up is positive, as in FreeType
  uint32_t w, h;
} Raster;

int32_t type_open(void);
// The font nearest to a family (which ends in a 0) at a weight. Below 0: there is no such family. "sans-serif" and "monospace" are
// always something.
int32_t type_font(const uint8_t *family, uint32_t weight, uint32_t italic);
// What the family of a font is called, as UTF-8 that ends in a 0.
const char *type_name(uint32_t font);
// The font for a letter in the words of another: that one if it has the letter. Below 0: none has.
int32_t type_other(uint32_t font, uint32_t letter);
// Ascent, descent and line gap in ems, all positive.
void type_lines(uint32_t font, float *into);
// Shapes one word or one space in one font. `tabular`: figures of one width.
size_t type_shape(uint32_t font, uint32_t tabular, const uint8_t *text, size_t length, Glyph *into, size_t room);
// For the 128 letters of ASCII: 1 where the letters beside one can make it another glyph, 2 where it can do
// that to the ones beside it. Kerning does not count.
void type_mixing(uint32_t font, uint32_t tabular, uint8_t *into);
// The coverage of a glyph at a size in device pixels, moved right by `shift` quarters of one. How many bytes, 0
// for a blank one.
size_t type_raster(uint32_t font, uint32_t glyph, float size, uint32_t shift, Raster *about, uint8_t *into, size_t room);
