// What happened in the window and nobody has read yet.
#include <stdlib.h>
#include <string.h>
#include "own.h"

typedef struct {
  RimEvent event;
  char *text;  // NULL for none
  size_t length;
} Entry;

static struct {
  Entry *all;
  size_t first, count, room;  // `room` is a power of two
  Entry last;                 // whose text `rim_text` gives
} queue;

static Entry *entry(size_t n) { return &queue.all[(queue.first + n) & (queue.room - 1)]; }

// Several moves are one, and so are turns of the wheel. Of sizes only the last counts.
static bool merged(RimEvent event) {
  Entry *last = queue.count ? entry(queue.count - 1) : NULL;
  if (last && last->event.what == event.what && last->event.mods == event.mods) {
    if (event.what == RIM_MOVE) {
      last->event = event;
      return true;
    }
    if (event.what == RIM_WHEEL) {
      last->event.x += event.x;
      last->event.y += event.y;
      return true;
    }
  }
  for (size_t i = 0; event.what == RIM_SIZE && i < queue.count; i++) {
    if (entry(i)->event.what == RIM_SIZE) entry(i)->event.what = RIM_NOTHING;
  }
  return false;
}

static bool make_room(void) {
  if (queue.count < queue.room) return true;
  size_t room = queue.room ? queue.room * 2 : 64;
  Entry *all = malloc(room * sizeof(Entry));
  if (!all) return false;
  for (size_t i = 0; i < queue.count; i++) all[i] = *entry(i);
  free(queue.all);
  queue.all = all;
  queue.first = 0;
  queue.room = room;
  return true;
}

void happened(RimEvent event, const char *text, size_t length) {
  if (merged(event) || !make_room()) return;
  Entry next = {event, length ? malloc(length) : NULL, length};
  if (next.text) memcpy(next.text, text, length);
  else next.length = 0;
  *entry(queue.count++) = next;
}

int32_t rim_event(RimEvent *event) {
  while (queue.count) {
    Entry next = *entry(0);
    queue.first = (queue.first + 1) & (queue.room - 1);
    queue.count--;
    if (next.event.what == RIM_NOTHING) continue;
    *event = next.event;
    if (event->what == RIM_SIZE) window.told = window.room;
    if (event->what == RIM_KEY || event->what == RIM_PASTE) {
      free(queue.last.text);
      queue.last = next;
    }
    return 1;
  }
  return 0;
}

size_t rim_text(uint8_t *into, size_t room) {
  size_t length = queue.last.length < room ? queue.last.length : room;
  if (length) memcpy(into, queue.last.text, length);
  return queue.last.length;
}

size_t happenings(void) { return queue.count; }

void queue_close(void) {
  for (size_t i = 0; i < queue.count; i++) free(entry(i)->text);
  free(queue.last.text);
  free(queue.all);
  memset(&queue, 0, sizeof queue);
}
