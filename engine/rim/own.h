// What the C files of the rim know of each other. Nobody else reads this.
#pragma once
#include <stdbool.h>
#include <sys/types.h>
#include <wayland-client.h>
#include "rim.h"

typedef struct {
  uint32_t width, height;  // logical pixels
  uint32_t scale;          // 120ths
  uint32_t serial;         // of the configure that asked for it
} Room;

// The other side counts on it.
_Static_assert(sizeof(RimEvent) == 28 && sizeof(Shape) == 40 && sizeof(Draw) == 40, "rim.koji says otherwise");

extern struct Window {
  struct wl_display *display;
  struct wl_surface *surface;
  struct wp_viewport *viewport;
  struct wl_seat *seat;
  struct wp_cursor_shape_manager_v1 *shapes;
  struct wl_data_device_manager *clips;
  uint32_t mods;     // which of RIM_SHIFT and the others are held
  uint32_t touched;  // the serial of the last key or button
  dev_t gpu;       // what the compositor draws with, 0 where it does not say
  Room room;       // what the compositor said last
  Room told;       // what the app was told last, and draws in
  bool behind;     // no frame has `room` yet
  bool waiting;    // for the display to show the last frame
  bool lost;       // nothing can be drawn any more
  bool refused;    // `rim_ready` said no, and `rim_wait` is to say when it is yes
} window;

// Device pixels of `n` logical ones.
static inline uint32_t device_pixels(uint32_t n, uint32_t scale) { return (n * scale + 60) / 120; }

int64_t millis_now(void);
// Says why on stderr, and is -1.
int32_t sorry(const char *what);

// queue.c: what `rim_event` gives. `text` is what a key types or a paste brings, and is copied.
void happened(RimEvent event, const char *text, size_t length);
size_t happenings(void);
void queue_close(void);

// window.c: right before a frame is handed over.
void frame_starts(void);

// input.c
void input_open(void);
void input_close(void);

// keyboard.c
void keyboard_open(struct wl_seat *seat);
void keyboard_close(void);
// When a held key says itself again, INT64_MAX for never.
int64_t keyboard_next(void);
void keyboard_repeat(int64_t now);

// clip.c
void clip_open(void);
void clip_close(void);
// Where a paste is coming in, -1 for nowhere, and what to do when it has something to read.
int32_t clip_file(void);
void clip_read(void);

// gpu.c
int32_t gpu_open(void);
// Waits until that is done. -1 if it failed, which it has said by then.
int32_t gpu_opened(void);
void gpu_close(void);
