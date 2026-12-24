// The pointer and the keyboard.
#include <linux/input-event-codes.h>
#include <locale.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon.h>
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

static struct {
  struct wl_keyboard *it;
  int32_t file;  // the keymap, unread until a key is pressed: reading it takes a while
  uint32_t size;
  struct xkb_context *context;
  struct xkb_keymap *keymap;
  struct xkb_state *state;
  struct xkb_compose_state *compose;
  uint32_t held, latched, locked, group, mods;
  int32_t rate, delay;
  int64_t next;
  uint32_t repeats;  // the key that is held
} keyboard = {.file = -1, .rate = 25, .delay = 600, .next = INT64_MAX};

static void tell(uint32_t what, uint32_t key, uint32_t millis, float x, float y) {
  happened((RimEvent){.what = what, .key = key, .mods = keyboard.mods, .millis = millis, .x = x, .y = y}, NULL, 0);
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
static bool sideways(uint32_t axis) { return axis == WL_POINTER_AXIS_HORIZONTAL_SCROLL || keyboard.mods & RIM_SHIFT; }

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

// ---- the keyboard ----

static void forget_keymap(void) {
  xkb_state_unref(keyboard.state);
  xkb_keymap_unref(keyboard.keymap);
  keyboard.state = NULL;
  keyboard.keymap = NULL;
  if (keyboard.file >= 0) close(keyboard.file);
  keyboard.file = -1;
}

static bool read_keymap(void) {
  if (keyboard.state) return true;
  if (keyboard.file < 0) return false;
  if (!keyboard.context) keyboard.context = xkb_context_new(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
  char *text = mmap(NULL, keyboard.size, PROT_READ, MAP_PRIVATE, keyboard.file, 0);
  if (text != MAP_FAILED) {
    keyboard.keymap = xkb_keymap_new_from_buffer(keyboard.context, text, strnlen(text, keyboard.size), XKB_KEYMAP_FORMAT_TEXT_V1, 0);
    munmap(text, keyboard.size);
  }
  close(keyboard.file);
  keyboard.file = -1;
  if (!keyboard.keymap) return sorry("the keymap cannot be read"), false;
  keyboard.state = xkb_state_new(keyboard.keymap);
  xkb_state_update_mask(keyboard.state, keyboard.held, keyboard.latched, keyboard.locked, 0, 0, keyboard.group);
  return true;
}

static void on_keymap(void *data, struct wl_keyboard *it, uint32_t format, int32_t file, uint32_t size) {
  (void)data, (void)it;
  forget_keymap();
  keyboard.next = INT64_MAX;
  if (format != WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1) {
    close(file);
    return;
  }
  keyboard.file = file;
  keyboard.size = size;
}

static void on_mods(void *data, struct wl_keyboard *it, uint32_t serial, uint32_t held, uint32_t latched, uint32_t locked, uint32_t group) {
  (void)data, (void)it, (void)serial;
  keyboard.held = held;
  keyboard.latched = latched;
  keyboard.locked = locked;
  keyboard.group = group;
  // The first eight modifiers are X11's own, in every keymap: Shift, Lock, Control, Mod1 for Alt, Mod4 for the logo.
  uint32_t on = held | latched | locked;
  keyboard.mods = (on & 1 ? RIM_SHIFT : 0) | (on & 4 ? RIM_CTRL : 0) | (on & 8 ? RIM_ALT : 0) | (on & 64 ? RIM_LOGO : 0);
  if (keyboard.state) xkb_state_update_mask(keyboard.state, held, latched, locked, 0, 0, group);
}

// The table of accents takes milliseconds to read, so it is read when somebody types one.
static xkb_keysym_t composed(xkb_keysym_t sym, char *text, size_t room) {
  bool dead = (sym >= XKB_KEY_dead_grave && sym <= XKB_KEY_dead_greek) || sym == XKB_KEY_Multi_key;
  if (!keyboard.compose) {
    if (!dead) return sym;
    const char *locale = setlocale(LC_CTYPE, NULL);
    if (!locale || !strcmp(locale, "C")) locale = getenv("LC_ALL");
    if (!locale || !*locale) locale = getenv("LC_CTYPE");
    if (!locale || !*locale) locale = getenv("LANG");
    struct xkb_compose_table *table =
        xkb_compose_table_new_from_locale(keyboard.context, locale && *locale ? locale : "C", XKB_COMPOSE_COMPILE_NO_FLAGS);
    if (!table) return sym;
    keyboard.compose = xkb_compose_state_new(table, XKB_COMPOSE_STATE_NO_FLAGS);
    xkb_compose_table_unref(table);
  }
  if (xkb_compose_state_feed(keyboard.compose, sym) == XKB_COMPOSE_FEED_IGNORED) return sym;
  switch (xkb_compose_state_get_status(keyboard.compose)) {
    case XKB_COMPOSE_COMPOSING:
    case XKB_COMPOSE_CANCELLED:
      return XKB_KEY_NoSymbol;
    case XKB_COMPOSE_COMPOSED:
      xkb_compose_state_get_utf8(keyboard.compose, text, room);
      sym = xkb_compose_state_get_one_sym(keyboard.compose);
      return sym == XKB_KEY_NoSymbol ? XKB_KEY_VoidSymbol : sym;
    default:
      return sym;
  }
}

static void press(uint32_t key, uint32_t millis, bool first) {
  char text[48] = "";
  xkb_keysym_t sym = xkb_state_key_get_one_sym(keyboard.state, key + 8);
  xkb_state_key_get_utf8(keyboard.state, key + 8, text, sizeof text);
  if (first) sym = composed(sym, text, sizeof text);
  if (sym == XKB_KEY_NoSymbol) return;
  bool control = (uint8_t)text[0] < 0x20 || text[0] == 0x7f;
  bool command = keyboard.mods & (RIM_CTRL | RIM_ALT | RIM_LOGO);
  RimEvent event = {.what = RIM_KEY, .key = sym, .mods = keyboard.mods | (first ? 0 : RIM_REPEAT), .millis = millis};
  happened(event, text, control || command ? 0 : strlen(text));
}

static void on_key(void *data, struct wl_keyboard *it, uint32_t serial, uint32_t millis, uint32_t key, uint32_t down) {
  (void)data, (void)it;
  window.touched = serial;
  if (down != WL_KEYBOARD_KEY_STATE_PRESSED) {
    if (key == keyboard.repeats) keyboard.next = INT64_MAX;
    return;
  }
  if (!read_keymap()) return;
  press(key, millis, true);
  if (keyboard.rate <= 0 || !xkb_keymap_key_repeats(keyboard.keymap, key + 8)) return;
  keyboard.repeats = key;
  keyboard.next = millis_now() + keyboard.delay;
}

int64_t input_next(void) { return keyboard.next; }

void input_repeat(int64_t now) {
  if (now < keyboard.next) return;
  press(keyboard.repeats, (uint32_t)now, false);
  // Late is late: what was missed is not made up for.
  keyboard.next = now + 1000 / keyboard.rate;
}

static void on_focus(void *data, struct wl_keyboard *it, uint32_t serial, struct wl_surface *surface, struct wl_array *keys) {
  (void)data, (void)it, (void)serial, (void)surface, (void)keys;
  tell(RIM_FOCUS, 1, 0, 0, 0);
}
static void on_blur(void *data, struct wl_keyboard *it, uint32_t serial, struct wl_surface *surface) {
  (void)data, (void)it, (void)serial, (void)surface;
  keyboard.next = INT64_MAX;
  tell(RIM_FOCUS, 0, 0, 0, 0);
}
static void on_repeat(void *data, struct wl_keyboard *it, int32_t rate, int32_t delay) {
  (void)data, (void)it;
  keyboard.rate = rate;
  keyboard.delay = delay;
}

static const struct wl_keyboard_listener keyboard_listener = {
    .keymap = on_keymap,
    .enter = on_focus,
    .leave = on_blur,
    .key = on_key,
    .modifiers = on_mods,
    .repeat_info = on_repeat,
};

// ---- the seat ----

static void on_seat(void *data, struct wl_seat *seat, uint32_t has) {
  (void)data;
  if (has & WL_SEAT_CAPABILITY_POINTER && !pointer.it) {
    pointer.it = wl_seat_get_pointer(seat);
    wl_pointer_add_listener(pointer.it, &pointer_listener, NULL);
    if (window.shapes) pointer.looks = wp_cursor_shape_manager_v1_get_pointer(window.shapes, pointer.it);
  }
  if (has & WL_SEAT_CAPABILITY_KEYBOARD && !keyboard.it) {
    keyboard.it = wl_seat_get_keyboard(seat);
    wl_keyboard_add_listener(keyboard.it, &keyboard_listener, NULL);
  }
}
static void on_seat_name(void *data, struct wl_seat *seat, const char *name) { (void)data, (void)seat, (void)name; }
static const struct wl_seat_listener seat_listener = {.capabilities = on_seat, .name = on_seat_name};

void input_open(void) {
  if (window.seat) wl_seat_add_listener(window.seat, &seat_listener, NULL);
}

void input_close(void) {
  if (pointer.looks) wp_cursor_shape_device_v1_destroy(pointer.looks);
  if (pointer.it) wl_pointer_release(pointer.it);
  if (keyboard.it) wl_keyboard_release(keyboard.it);
  forget_keymap();
  xkb_compose_state_unref(keyboard.compose);
  xkb_context_unref(keyboard.context);
  keyboard.compose = NULL;
  keyboard.context = NULL;
  keyboard.it = NULL;
  keyboard.next = INT64_MAX;
  memset(&pointer, 0, sizeof pointer);
}
