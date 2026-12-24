// The seat, and the pointer.
#include <linux/input-event-codes.h>
#include <string.h>
#include "own.h"
#include "protocols/cursor-shape-v1.h"

// Logical pixels for one notch of a wheel: three lines, as in mirin.
#define NOTCH 78.0f

static struct {
  struct wl_pointer *it;
  struct wp_cursor_shape_device_v1 *looks;
  float x, y;
  uint32_t entered, shape;
  float pixels_x, pixels_y, notches_x, notches_y;
  bool wheel;
} pointer;

static void tell(uint32_t what, uint32_t key, uint32_t millis, float x, float y) {
  happened((RimEvent){.what = what, .key = key, .mods = window.mods, .millis = millis, .x = x, .y = y}, NULL, 0);
}

// ---- the pointer ----

static void show_cursor(void) {
  static const uint32_t shapes[] = {
      WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_DEFAULT,
      WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_POINTER,
      WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_TEXT,
  };
  if (pointer.looks && pointer.entered) wp_cursor_shape_device_v1_set_shape(pointer.looks, pointer.entered, shapes[pointer.shape]);
}

void rim_cursor(uint32_t shape) {
  if (shape > 2 || shape == pointer.shape) return;
  pointer.shape = shape;
  show_cursor();
}

static void on_motion(void *data, struct wl_pointer *it, uint32_t millis, wl_fixed_t x, wl_fixed_t y) {
  (void)data, (void)it;
  pointer.x = (float)wl_fixed_to_double(x);
  pointer.y = (float)wl_fixed_to_double(y);
  tell(RIM_MOVE, 0, millis, pointer.x, pointer.y);
}
static void on_enter(void *data, struct wl_pointer *it, uint32_t serial, struct wl_surface *surface, wl_fixed_t x, wl_fixed_t y) {
  (void)surface;
  pointer.entered = serial;
  show_cursor();
  on_motion(data, it, 0, x, y);
}
static void on_leave(void *data, struct wl_pointer *it, uint32_t serial, struct wl_surface *surface) {
  (void)data, (void)it, (void)serial, (void)surface;
  pointer.entered = 0;
  tell(RIM_LEAVE, 0, 0, pointer.x, pointer.y);
}
static void on_button(void *data, struct wl_pointer *it, uint32_t serial, uint32_t millis, uint32_t button, uint32_t down) {
  (void)data, (void)it;
  window.touched = serial;
  if (button < BTN_LEFT || button > BTN_MIDDLE) return;
  tell(down ? RIM_DOWN : RIM_UP, button - BTN_LEFT + 1, millis, pointer.x, pointer.y);
}
static bool sideways(uint32_t axis) { return axis == WL_POINTER_AXIS_HORIZONTAL_SCROLL || window.mods & RIM_SHIFT; }

static void on_axis(void *data, struct wl_pointer *it, uint32_t millis, uint32_t axis, wl_fixed_t value) {
  (void)data, (void)it, (void)millis;
  *(sideways(axis) ? &pointer.pixels_x : &pointer.pixels_y) += (float)wl_fixed_to_double(value);
}
static void on_axis_source(void *data, struct wl_pointer *it, uint32_t source) {
  (void)data, (void)it;
  pointer.wheel = source == WL_POINTER_AXIS_SOURCE_WHEEL;
}
static void on_axis_stop(void *data, struct wl_pointer *it, uint32_t millis, uint32_t axis) { (void)data, (void)it, (void)millis, (void)axis; }
static void on_axis_120(void *data, struct wl_pointer *it, uint32_t axis, int32_t part) {
  (void)data, (void)it;
  *(sideways(axis) ? &pointer.notches_x : &pointer.notches_y) += (float)part / 120.0f;
}
static void on_axis_discrete(void *data, struct wl_pointer *it, uint32_t axis, int32_t steps) { on_axis_120(data, it, axis, steps * 120); }
static void on_axis_direction(void *data, struct wl_pointer *it, uint32_t axis, uint32_t direction) { (void)data, (void)it, (void)axis, (void)direction; }

// Several lines of the compositor's are one thing that happened. A wheel says pixels too, which are not used.
static void on_group(void *data, struct wl_pointer *it) {
  (void)data, (void)it;
  float x = pointer.notches_x * NOTCH, y = pointer.notches_y * NOTCH;
  if (!pointer.wheel) x += pointer.pixels_x, y += pointer.pixels_y;
  if (x != 0 || y != 0) tell(RIM_WHEEL, 0, 0, x, y);
  pointer.pixels_x = pointer.pixels_y = pointer.notches_x = pointer.notches_y = 0;
  pointer.wheel = false;
}

static const struct wl_pointer_listener pointer_listener = {
    .enter = on_enter,
    .leave = on_leave,
    .motion = on_motion,
    .button = on_button,
    .axis = on_axis,
    .frame = on_group,
    .axis_source = on_axis_source,
    .axis_stop = on_axis_stop,
    .axis_discrete = on_axis_discrete,
    .axis_value120 = on_axis_120,
    .axis_relative_direction = on_axis_direction,
};

// ---- the seat ----

static void pointer_close(void) {
  if (pointer.looks) wp_cursor_shape_device_v1_destroy(pointer.looks);
  if (pointer.it) wl_pointer_release(pointer.it);
  uint32_t shape = pointer.shape;
  memset(&pointer, 0, sizeof pointer);
  pointer.shape = shape;
}

// Also says when the last mouse was pulled out, and one that is put in later is to be asked for anew.
static void on_seat(void *data, struct wl_seat *seat, uint32_t has) {
  (void)data;
  if (has & WL_SEAT_CAPABILITY_POINTER && !pointer.it) {
    pointer.it = wl_seat_get_pointer(seat);
    wl_pointer_add_listener(pointer.it, &pointer_listener, NULL);
    if (window.shapes) pointer.looks = wp_cursor_shape_manager_v1_get_pointer(window.shapes, pointer.it);
  }
  if (!(has & WL_SEAT_CAPABILITY_POINTER)) pointer_close();
  if (has & WL_SEAT_CAPABILITY_KEYBOARD) keyboard_open(seat);
  else keyboard_close();
}
static void on_seat_name(void *data, struct wl_seat *seat, const char *name) { (void)data, (void)seat, (void)name; }
static const struct wl_seat_listener seat_listener = {.capabilities = on_seat, .name = on_seat_name};

void input_open(void) {
  if (window.seat) wl_seat_add_listener(window.seat, &seat_listener, NULL);
}

void input_close(void) {
  pointer_close();
  keyboard_close();
}
