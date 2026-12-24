// The keyboard: what a key is, what it types, and that it says itself again while it is held.
#include <locale.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon.h>
#include "own.h"

static struct {
  struct wl_keyboard *it;
  int32_t file;  // the keymap, unread until a key is pressed: reading it takes a while
  uint32_t size;
  struct xkb_context *context;
  struct xkb_keymap *keymap;
  struct xkb_state *state;
  struct xkb_compose_state *compose;
  uint32_t held, latched, locked, group;
  int32_t rate, delay;
  int64_t next;
  uint32_t repeats;  // the key that is held
} keyboard = {.file = -1, .rate = 25, .delay = 600, .next = INT64_MAX};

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
  window.mods = (on & 1 ? RIM_SHIFT : 0) | (on & 4 ? RIM_CTRL : 0) | (on & 8 ? RIM_ALT : 0) | (on & 64 ? RIM_LOGO : 0);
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

// Ctrl+C is where C is on a keyboard that has it, also while it writes Greek.
static xkb_keysym_t latin(uint32_t code, xkb_keysym_t sym) {
  if (xkb_keysym_to_utf32(sym) < 0x80) return sym;
  xkb_layout_index_t count = xkb_keymap_num_layouts_for_key(keyboard.keymap, code);
  for (xkb_layout_index_t i = 0; i < count; i++) {
    const xkb_keysym_t *all;
    if (xkb_keymap_key_get_syms_by_level(keyboard.keymap, code, i, 0, &all) != 1) continue;
    uint32_t letter = xkb_keysym_to_utf32(all[0]);
    if (letter > 0x20 && letter < 0x7f) return all[0];
  }
  return sym;
}

static void press(uint32_t key, uint32_t millis, bool first) {
  char text[48] = "";
  xkb_keysym_t sym = xkb_state_key_get_one_sym(keyboard.state, key + 8);
  xkb_state_key_get_utf8(keyboard.state, key + 8, text, sizeof text);
  if (first) sym = composed(sym, text, sizeof text);
  if (sym == XKB_KEY_NoSymbol) return;
  bool control = (uint8_t)text[0] < 0x20 || text[0] == 0x7f;
  bool command = window.mods & (RIM_CTRL | RIM_ALT | RIM_LOGO);
  if (command) sym = latin(key + 8, sym);
  RimEvent event = {.what = RIM_KEY, .key = sym, .mods = window.mods | (first ? 0 : RIM_REPEAT), .millis = millis};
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

int64_t keyboard_next(void) { return keyboard.next; }

void keyboard_repeat(int64_t now) {
  if (now < keyboard.next) return;
  press(keyboard.repeats, (uint32_t)now, false);
  // Late is late: what was missed is not made up for.
  keyboard.next = now + 1000 / keyboard.rate;
}

static void on_focus(void *data, struct wl_keyboard *it, uint32_t serial, struct wl_surface *surface, struct wl_array *keys) {
  (void)data, (void)it, (void)serial, (void)surface, (void)keys;
  happened((RimEvent){.what = RIM_FOCUS, .key = 1}, NULL, 0);
}
static void on_blur(void *data, struct wl_keyboard *it, uint32_t serial, struct wl_surface *surface) {
  (void)data, (void)it, (void)serial, (void)surface;
  keyboard.next = INT64_MAX;
  happened((RimEvent){.what = RIM_FOCUS}, NULL, 0);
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

void keyboard_open(struct wl_seat *seat) {
  if (keyboard.it) return;
  keyboard.it = wl_seat_get_keyboard(seat);
  wl_keyboard_add_listener(keyboard.it, &keyboard_listener, NULL);
}

void keyboard_close(void) {
  if (keyboard.it) wl_keyboard_release(keyboard.it);
  forget_keymap();
  xkb_compose_state_unref(keyboard.compose);
  xkb_context_unref(keyboard.context);
  keyboard.compose = NULL;
  keyboard.context = NULL;
  keyboard.it = NULL;
  keyboard.next = INT64_MAX;
}
