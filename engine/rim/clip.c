// The clipboard.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "own.h"

// What text is called there, the best name first.
static const char *const NAMES[] = {"text/plain;charset=utf-8", "UTF8_STRING", "text/plain"};
#define NAMES_COUNT 3

typedef struct {
  struct wl_data_offer *it;
  uint32_t name;  // in NAMES, NAMES_COUNT if it is no text
} Offer;

typedef struct {
  int32_t file;
  size_t length;
  char text[];
} Parcel;

static struct {
  struct wl_data_device *device;
  Offer coming, there, dragged;
  struct wl_data_source *ours;  // NULL once somebody else has copied something
  char *copied;
  size_t copied_length;
  int32_t file;  // of the paste that is coming in
  char *pasted;
  size_t length, room;
} clip = {.file = -1};

static void drop_offer(Offer *offer) {
  if (offer->it) wl_data_offer_destroy(offer->it);
  *offer = (Offer){0};
}

// ---- what others copied ----

static void on_name(void *data, struct wl_data_offer *it, const char *name) {
  (void)data;
  if (it != clip.coming.it) return;
  for (uint32_t i = 0; i < clip.coming.name; i++) {
    if (!strcmp(name, NAMES[i])) clip.coming.name = i;
  }
}
static void on_actions(void *data, struct wl_data_offer *it, uint32_t actions) { (void)data, (void)it, (void)actions; }
static const struct wl_data_offer_listener offer_listener = {.offer = on_name, .source_actions = on_actions, .action = on_actions};

static void on_offer(void *data, struct wl_data_device *device, struct wl_data_offer *it) {
  (void)data, (void)device;
  drop_offer(&clip.coming);
  clip.coming = (Offer){it, NAMES_COUNT};
  wl_data_offer_add_listener(it, &offer_listener, NULL);
}

static void take(Offer *into, struct wl_data_offer *it) {
  drop_offer(into);
  if (!it || it != clip.coming.it) return;
  *into = clip.coming;
  clip.coming = (Offer){0};
}
static void on_selection(void *data, struct wl_data_device *device, struct wl_data_offer *it) {
  (void)data, (void)device;
  take(&clip.there, it);
}

// Nothing can be dropped here. What is dragged over the window is let go of.
static void on_drag(void *data, struct wl_data_device *device, uint32_t serial, struct wl_surface *surface, wl_fixed_t x, wl_fixed_t y, struct wl_data_offer *it) {
  (void)data, (void)device, (void)serial, (void)surface, (void)x, (void)y;
  take(&clip.dragged, it);
}
static void on_drag_end(void *data, struct wl_data_device *device) {
  (void)data, (void)device;
  drop_offer(&clip.dragged);
}
static void on_drag_motion(void *data, struct wl_data_device *device, uint32_t millis, wl_fixed_t x, wl_fixed_t y) {
  (void)data, (void)device, (void)millis, (void)x, (void)y;
}
static const struct wl_data_device_listener device_listener = {
    .data_offer = on_offer,
    .enter = on_drag,
    .leave = on_drag_end,
    .motion = on_drag_motion,
    .drop = on_drag_end,
    .selection = on_selection,
};

static void paste_ends(void) {
  if (clip.file >= 0) close(clip.file);
  free(clip.pasted);
  clip.file = -1;
  clip.pasted = NULL;
  clip.length = clip.room = 0;
}

void rim_paste(void) {
  if (clip.ours) {
    happened((RimEvent){.what = RIM_PASTE}, clip.copied, clip.copied_length);
    return;
  }
  if (!clip.there.it || clip.there.name == NAMES_COUNT) return;
  paste_ends();
  int ends[2];
  if (pipe2(ends, O_CLOEXEC | O_NONBLOCK)) return;
  // Only our end does not wait: whoever writes may not know how to go on after being told to.
  fcntl(ends[1], F_SETFL, 0);
  wl_data_offer_receive(clip.there.it, NAMES[clip.there.name], ends[1]);
  close(ends[1]);
  clip.file = ends[0];
}

int32_t clip_file(void) { return clip.file; }

void clip_read(void) {
  for (;;) {
    if (clip.length == clip.room) {
      size_t room = clip.room ? clip.room * 2 : 4096;
      char *all = realloc(clip.pasted, room);
      if (!all) return paste_ends();
      clip.pasted = all;
      clip.room = room;
    }
    ssize_t some = read(clip.file, clip.pasted + clip.length, clip.room - clip.length);
    if (some < 0 && errno == EINTR) continue;
    if (some < 0 && errno == EAGAIN) return;
    if (some > 0) {
      clip.length += (size_t)some;
      continue;
    }
    if (some == 0 && clip.length) happened((RimEvent){.what = RIM_PASTE}, clip.pasted, clip.length);
    return paste_ends();
  }
}

// ---- what was copied here ----

// Whoever pastes may read as slowly as they like, or leave in the middle, so a thread of its own waits for them.
static void *deliver(void *data) {
  Parcel *parcel = data;
  sigset_t broken;
  sigemptyset(&broken);
  sigaddset(&broken, SIGPIPE);
  pthread_sigmask(SIG_BLOCK, &broken, NULL);
  for (size_t at = 0; at < parcel->length;) {
    ssize_t some = write(parcel->file, parcel->text + at, parcel->length - at);
    if (some < 0 && errno == EINTR) continue;
    if (some <= 0) break;
    at += (size_t)some;
  }
  close(parcel->file);
  free(parcel);
  return NULL;
}

static void on_send(void *data, struct wl_data_source *source, const char *name, int32_t file) {
  (void)data, (void)name;
  Parcel *parcel = source == clip.ours ? malloc(sizeof(Parcel) + clip.copied_length) : NULL;
  pthread_t thread;
  if (parcel) {
    parcel->file = file;
    parcel->length = clip.copied_length;
    if (clip.copied_length) memcpy(parcel->text, clip.copied, clip.copied_length);
    if (!pthread_create(&thread, NULL, deliver, parcel)) {
      pthread_detach(thread);
      return;
    }
  }
  free(parcel);
  close(file);
}
static void on_cancelled(void *data, struct wl_data_source *source) {
  (void)data;
  wl_data_source_destroy(source);
  if (source == clip.ours) clip.ours = NULL;
}
static void on_target(void *data, struct wl_data_source *source, const char *name) { (void)data, (void)source, (void)name; }
static void on_drop(void *data, struct wl_data_source *source) { (void)data, (void)source; }
static void on_action(void *data, struct wl_data_source *source, uint32_t action) { (void)data, (void)source, (void)action; }
static const struct wl_data_source_listener source_listener = {
    .target = on_target,
    .send = on_send,
    .cancelled = on_cancelled,
    .dnd_drop_performed = on_drop,
    .dnd_finished = on_drop,
    .action = on_action,
};

void rim_copy(const uint8_t *text, size_t length) {
  if (!clip.device) return;
  char *copied = malloc(length + 1);
  if (!copied) return;
  if (length) memcpy(copied, text, length);
  free(clip.copied);
  clip.copied = copied;
  clip.copied_length = length;
  if (clip.ours) wl_data_source_destroy(clip.ours);
  clip.ours = wl_data_device_manager_create_data_source(window.clips);
  wl_data_source_add_listener(clip.ours, &source_listener, NULL);
  for (uint32_t i = 0; i < NAMES_COUNT; i++) wl_data_source_offer(clip.ours, NAMES[i]);
  wl_data_device_set_selection(clip.device, clip.ours, window.touched);
}

void clip_open(void) {
  if (!window.clips || !window.seat) return;
  clip.device = wl_data_device_manager_get_data_device(window.clips, window.seat);
  wl_data_device_add_listener(clip.device, &device_listener, NULL);
}

void clip_close(void) {
  paste_ends();
  drop_offer(&clip.coming);
  drop_offer(&clip.there);
  drop_offer(&clip.dragged);
  if (clip.ours) wl_data_source_destroy(clip.ours);
  if (clip.device) wl_data_device_destroy(clip.device);
  free(clip.copied);
  memset(&clip, 0, sizeof clip);
  clip.file = -1;
}
