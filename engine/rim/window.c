// A window on Wayland, and the one place that sleeps.
#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "own.h"
#include "protocols/cursor-shape-v1.h"
#include "protocols/fractional-scale-v1.h"
#include "protocols/linux-dmabuf-v1.h"
#include "protocols/viewporter.h"
#include "protocols/xdg-decoration-unstable-v1.h"
#include "protocols/xdg-shell.h"

struct Window window;

static struct {
  struct wl_registry *registry;
  struct wl_compositor *compositor;
  struct xdg_wm_base *shell;
  struct zxdg_decoration_manager_v1 *decorations;
  struct wp_viewporter *viewporter;
  struct wp_fractional_scale_manager_v1 *scales;
  struct zwp_linux_dmabuf_v1 *buffers;
  struct xdg_surface *role;
  struct xdg_toplevel *top;
  struct wl_callback *frame;
  struct wp_fractional_scale_v1 *scale;
  struct zxdg_toplevel_decoration_v1 *decoration;
  uint32_t width, height;  // of the configure that is coming in
  uint32_t answered;       // the serial of the last one that was told it was heard
  bool configured;
} own;

// ---- what the compositor says ----

static void resized(void) {
  window.behind = true;
  happened((RimEvent){.what = RIM_SIZE, .x = window.room.width, .y = window.room.height, .scale = window.room.scale / 120.0f}, NULL, 0);
}

static void on_ping(void *data, struct xdg_wm_base *shell, uint32_t serial) {
  (void)data;
  xdg_wm_base_pong(shell, serial);
}
static const struct xdg_wm_base_listener shell_listener = {.ping = on_ping};

static void on_top_configure(void *data, struct xdg_toplevel *top, int32_t width, int32_t height, struct wl_array *states) {
  (void)data, (void)top, (void)states;
  own.width = width > 0 ? (uint32_t)width : window.room.width;
  own.height = height > 0 ? (uint32_t)height : window.room.height;
}
static void on_top_close(void *data, struct xdg_toplevel *top) {
  (void)data, (void)top;
  happened((RimEvent){.what = RIM_CLOSE}, NULL, 0);
}
static void on_bounds(void *data, struct xdg_toplevel *top, int32_t width, int32_t height) {
  (void)data, (void)top, (void)width, (void)height;
}
static void on_capabilities(void *data, struct xdg_toplevel *top, struct wl_array *all) { (void)data, (void)top, (void)all; }
static const struct xdg_toplevel_listener top_listener = {
    .configure = on_top_configure,
    .close = on_top_close,
    .configure_bounds = on_bounds,
    .wm_capabilities = on_capabilities,
};

// Each is answered once: a change of scale comes without one.
static void answer(uint32_t serial) {
  if (serial == own.answered) return;
  xdg_surface_ack_configure(own.role, serial);
  own.answered = serial;
}

static void on_configure(void *data, struct xdg_surface *role, uint32_t serial) {
  (void)data, (void)role;
  bool other = own.width != window.room.width || own.height != window.room.height;
  window.room.width = own.width;
  window.room.height = own.height;
  window.room.serial = serial;
  if (other || !own.configured) {
    own.configured = true;
    resized();
  } else if (!window.behind) {
    answer(serial);
    wl_surface_commit(window.surface);
  }
}
static const struct xdg_surface_listener role_listener = {.configure = on_configure};

static void on_scale(void *data, struct wp_fractional_scale_v1 *it, uint32_t scale) {
  (void)data, (void)it;
  if (scale == window.room.scale) return;
  window.room.scale = scale;
  if (own.configured) resized();
}
static const struct wp_fractional_scale_v1_listener scale_listener = {.preferred_scale = on_scale};

static void on_table(void *data, struct zwp_linux_dmabuf_feedback_v1 *it, int32_t file, uint32_t size) {
  (void)data, (void)it, (void)size;
  close(file);
}
static void on_device(void *data, struct zwp_linux_dmabuf_feedback_v1 *it, struct wl_array *device) {
  (void)data, (void)it;
  if (device->size == sizeof window.gpu) memcpy(&window.gpu, device->data, sizeof window.gpu);
}
static void on_feedback(void *data, struct zwp_linux_dmabuf_feedback_v1 *it) { (void)data, (void)it; }
static void on_tranche(void *data, struct zwp_linux_dmabuf_feedback_v1 *it, struct wl_array *some) { (void)data, (void)it, (void)some; }
static void on_flags(void *data, struct zwp_linux_dmabuf_feedback_v1 *it, uint32_t flags) { (void)data, (void)it, (void)flags; }
static const struct zwp_linux_dmabuf_feedback_v1_listener feedback_listener = {
    .done = on_feedback,
    .format_table = on_table,
    .main_device = on_device,
    .tranche_done = on_feedback,
    .tranche_target_device = on_tranche,
    .tranche_formats = on_tranche,
    .tranche_flags = on_flags,
};

static void on_frame(void *data, struct wl_callback *frame, uint32_t millis) {
  (void)data, (void)millis;
  wl_callback_destroy(frame);
  own.frame = NULL;
  window.waiting = false;
}
static const struct wl_callback_listener frame_listener = {.done = on_frame};

static void on_global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
  (void)data;
#define BIND(at, type, most) \
  if (!strcmp(interface, type##_interface.name)) at = wl_registry_bind(registry, name, &type##_interface, version < most ? version : most)
  BIND(own.compositor, wl_compositor, 5);
  BIND(own.shell, xdg_wm_base, 5);
  BIND(own.decorations, zxdg_decoration_manager_v1, 1);
  BIND(own.viewporter, wp_viewporter, 1);
  BIND(own.scales, wp_fractional_scale_manager_v1, 1);
  BIND(window.clips, wl_data_device_manager, 3);
  BIND(window.shapes, wp_cursor_shape_manager_v1, 1);
  if (version >= 4) BIND(own.buffers, zwp_linux_dmabuf_v1, 4);
  if (!window.seat && version >= 5) BIND(window.seat, wl_seat, 9);
#undef BIND
}
static void on_gone(void *data, struct wl_registry *registry, uint32_t name) { (void)data, (void)registry, (void)name; }
static const struct wl_registry_listener registry_listener = {.global = on_global, .global_remove = on_gone};

// ---- what the app asks ----

int32_t sorry(const char *what) {
  fprintf(stderr, "rim: %s\n", what);
  return -1;
}

int64_t millis_now(void) {
  struct timespec now;
  clock_gettime(CLOCK_MONOTONIC, &now);
  return now.tv_sec * 1000 + now.tv_nsec / 1000000;
}

int32_t rim_open(const uint8_t *title, const uint8_t *app, uint32_t width, uint32_t height) {
  window.display = wl_display_connect(NULL);
  if (!window.display) return sorry("no Wayland compositor answers");
  own.registry = wl_display_get_registry(window.display);
  wl_registry_add_listener(own.registry, &registry_listener, NULL);
  wl_display_roundtrip(window.display);
  if (!own.compositor || !own.shell || !own.viewporter) return sorry("the compositor lacks xdg-shell or viewporter");
  window.room = (Room){.width = width, .height = height, .scale = 120};
  xdg_wm_base_add_listener(own.shell, &shell_listener, NULL);
  input_open();
  clip_open();
  window.surface = wl_compositor_create_surface(own.compositor);
  window.viewport = wp_viewporter_get_viewport(own.viewporter, window.surface);
  if (own.scales) {
    own.scale = wp_fractional_scale_manager_v1_get_fractional_scale(own.scales, window.surface);
    wp_fractional_scale_v1_add_listener(own.scale, &scale_listener, NULL);
  }
  own.role = xdg_wm_base_get_xdg_surface(own.shell, window.surface);
  xdg_surface_add_listener(own.role, &role_listener, NULL);
  own.top = xdg_surface_get_toplevel(own.role);
  xdg_toplevel_add_listener(own.top, &top_listener, NULL);
  xdg_toplevel_set_title(own.top, (const char *)title);
  xdg_toplevel_set_app_id(own.top, (const char *)app);
  if (own.decorations) {
    own.decoration = zxdg_decoration_manager_v1_get_toplevel_decoration(own.decorations, own.top);
    zxdg_toplevel_decoration_v1_set_mode(own.decoration, ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE);
  }
  struct zwp_linux_dmabuf_feedback_v1 *feedback = NULL;
  if (own.buffers) {
    feedback = zwp_linux_dmabuf_v1_get_default_feedback(own.buffers);
    zwp_linux_dmabuf_feedback_v1_add_listener(feedback, &feedback_listener, NULL);
  }
  wl_surface_commit(window.surface);
  while (!own.configured) {
    if (wl_display_roundtrip(window.display) < 0) return sorry("the compositor hung up");
  }
  if (feedback) zwp_linux_dmabuf_feedback_v1_destroy(feedback);
  return gpu_open();
}

void rim_close(void) {
  if (!window.display) return;
  gpu_close();
  clip_close();
  input_close();
#define DROP(it, how) \
  if (it) how(it)
  DROP(own.frame, wl_callback_destroy);
  DROP(own.decoration, zxdg_toplevel_decoration_v1_destroy);
  DROP(own.scale, wp_fractional_scale_v1_destroy);
  DROP(window.viewport, wp_viewport_destroy);
  DROP(own.top, xdg_toplevel_destroy);
  DROP(own.role, xdg_surface_destroy);
  DROP(window.surface, wl_surface_destroy);
  DROP(window.clips, wl_data_device_manager_destroy);
  DROP(window.shapes, wp_cursor_shape_manager_v1_destroy);
  DROP(window.seat, wl_seat_destroy);
  DROP(own.buffers, zwp_linux_dmabuf_v1_destroy);
  DROP(own.scales, wp_fractional_scale_manager_v1_destroy);
  DROP(own.viewporter, wp_viewporter_destroy);
  DROP(own.decorations, zxdg_decoration_manager_v1_destroy);
  DROP(own.shell, xdg_wm_base_destroy);
  DROP(own.compositor, wl_compositor_destroy);
  DROP(own.registry, wl_registry_destroy);
#undef DROP
  wl_display_disconnect(window.display);
  memset(&window, 0, sizeof window);
  memset(&own, 0, sizeof own);
  queue_close();
}

int32_t rim_ready(void) {
  window.refused = window.waiting;
  return !window.waiting;
}

void frame_starts(void) {
  if (window.behind) {
    window.behind = window.told.width != window.room.width || window.told.height != window.room.height || window.told.scale != window.room.scale;
    answer(window.behind ? window.told.serial : window.room.serial);
  }
  if (own.frame) wl_callback_destroy(own.frame);
  own.frame = wl_surface_frame(window.surface);
  wl_callback_add_listener(own.frame, &frame_listener, NULL);
  window.waiting = true;
}

#define FILES 64

int32_t rim_wait(const int32_t *files, uint8_t *ready, size_t count, int32_t millis) {
  // The first is the compositor and the second a paste. `poll` passes over a file of -1.
  struct pollfd all[FILES + 2];
  if (window.lost) return -1;
  if (count > FILES) return sorry("too many files to wait for");
  for (size_t i = 0; i < count; i++) all[i + 2] = (struct pollfd){.fd = files[i], .events = POLLIN};
  int64_t until = millis < 0 ? INT64_MAX : millis_now() + millis;
  for (;;) {
    while (wl_display_prepare_read(window.display)) {
      if (wl_display_dispatch_pending(window.display) < 0) return -1;
    }
    bool full = wl_display_flush(window.display) < 0 && errno == EAGAIN;
    all[0] = (struct pollfd){.fd = wl_display_get_fd(window.display), .events = POLLIN | (full ? POLLOUT : 0)};
    all[1] = (struct pollfd){.fd = clip_file(), .events = POLLIN};
    int64_t next = keyboard_next(), left = 0;
    if (next > until) next = until;
    bool over = happenings() || (window.refused && !window.waiting);
    if (!over && next == INT64_MAX) left = -1;
    else if (!over) left = next - millis_now();
    if (next != INT64_MAX && left < 0) left = 0;
    int some = poll(all, count + 2, left > 1 << 30 ? 1 << 30 : (int)left);
    if (some > 0 && all[0].revents & (POLLIN | POLLERR | POLLHUP)) {
      if (wl_display_read_events(window.display) < 0) return -1;
    } else {
      wl_display_cancel_read(window.display);
    }
    if (wl_display_dispatch_pending(window.display) < 0) return -1;
    if (some > 0 && all[1].revents) clip_read();
    if (next != INT64_MAX) keyboard_repeat(millis_now());
    for (size_t i = 0; i < count; i++) {
      ready[i] = some > 0 && all[i + 2].revents != 0;
      over |= ready[i];
    }
    if (window.refused && !window.waiting) over = true;
    if (over || happenings()) break;
    if (until != INT64_MAX && millis_now() >= until) break;
  }
  if (!window.waiting) window.refused = false;
  return 0;
}
