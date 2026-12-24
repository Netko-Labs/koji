// What happened in the window and nobody has read yet.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "own.h"

typedef struct {
  RimEvent event;
  char text[48];
} Entry;

static struct {
  Entry *all;
  size_t first, count, room;  // `room` is a power of two
  char typed[48];
} queue;

static Entry *entry(size_t n) { return &queue.all[(queue.first + n) & (queue.room - 1)]; }

void happened(RimEvent event, const char *text) {
  Entry *last = queue.count ? entry(queue.count - 1) : NULL;
  if (last && last->event.what == event.what && last->event.mods == event.mods) {
    if (event.what == RIM_MOVE) {
      last->event = event;
      return;
    }
    if (event.what == RIM_WHEEL) {
      last->event.x += event.x;
      last->event.y += event.y;
      last->event.millis = event.millis;
      return;
    }
  }
  if (event.what == RIM_SIZE) {
    for (size_t i = 0; i < queue.count; i++) {
      if (entry(i)->event.what == RIM_SIZE) entry(i)->event.what = RIM_NOTHING;
    }
  }
  if (queue.count == queue.room) {
    size_t room = queue.room ? queue.room * 2 : 64;
    Entry *all = malloc(room * sizeof(Entry));
    if (!all) return;
    for (size_t i = 0; i < queue.count; i++) all[i] = *entry(i);
    free(queue.all);
    queue.all = all;
    queue.first = 0;
    queue.room = room;
  }
  Entry *next = entry(queue.count++);
  next->event = event;
  snprintf(next->text, sizeof next->text, "%s", text ? text : "");
}

int32_t rim_event(RimEvent *event) {
  while (queue.count) {
    Entry *next = entry(0);
    queue.first = (queue.first + 1) & (queue.room - 1);
    queue.count--;
    if (next->event.what == RIM_NOTHING) continue;
    *event = next->event;
    if (event->what == RIM_SIZE) window.told = window.room;
    if (event->what == RIM_KEY) memcpy(queue.typed, next->text, sizeof queue.typed);
    return 1;
  }
  return 0;
}

size_t rim_text(uint8_t *into, size_t room) {
  size_t length = strlen(queue.typed);
  if (length > room) return 0;
  memcpy(into, queue.typed, length);
  return length;
}

size_t happenings(void) { return queue.count; }

void queue_close(void) {
  free(queue.all);
  memset(&queue, 0, sizeof queue);
}
