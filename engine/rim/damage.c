// What is new since the last frame, and where that shows.
#include <stdlib.h>
#include <string.h>
#include "damage.h"

// Changes that are known one by one. With more, all that is drawn from between the first and the last counts.
#define FEW 64

static struct {
  struct {
    uint32_t at;
    Shape was;
  } changes[FEW];
  size_t count;
  uint32_t low, high;  // of those that are more than a FEW
  Draw *draws;
  size_t drawn, draw_room;
} known;

void damage_shape(uint32_t at, const Shape *was) {
  if (known.count < FEW) {
    known.changes[known.count].at = at;
    known.changes[known.count].was = *was;
  } else {
    if (known.count == FEW || at < known.low) known.low = at;
    if (known.count == FEW || at >= known.high) known.high = at + 1;
  }
  known.count++;
}

static Area changed_in(const Shape *shapes, const Draw *draw, bool before) {
  Area all = {0};
  uint32_t end = draw->first + draw->count;
  if (known.count > FEW && draw->first < known.high && end > known.low) return area_cut(draw);
  for (size_t i = 0; i < known.count && i < FEW; i++) {
    uint32_t at = known.changes[i].at;
    if (at < draw->first || at >= end) continue;
    Area one = area_shape(before ? &known.changes[i].was : &shapes[at], draw);
    if (!area_empty(one)) all = area_both(all, one);
  }
  return all;
}

Area damage_find(const Shape *shapes, const Draw *draws, size_t count) {
  Area all = {0};
  for (size_t i = 0; i < count || i < known.drawn; i++) {
    const Draw *was = i < known.drawn ? &known.draws[i] : NULL, *is = i < count ? &draws[i] : NULL;
    if (was && is && !memcmp(was, is, sizeof(Draw))) {
      if (!known.count) continue;
      all = area_both(all, area_both(changed_in(shapes, was, true), changed_in(shapes, is, false)));
      continue;
    }
    if (was && was->count) all = area_both(all, area_cut(was));
    if (is && is->count) all = area_both(all, area_cut(is));
  }
  return all;
}

void damage_done(const Draw *draws, size_t count) {
  known.count = 0;
  if (count > known.draw_room) {
    Draw *all = realloc(known.draws, count * sizeof(Draw));
    if (!all) {
      known.drawn = 0;
      return;
    }
    known.draws = all;
    known.draw_room = count;
  }
  if (count) memcpy(known.draws, draws, count * sizeof(Draw));
  known.drawn = count;
}

void damage_close(void) {
  free(known.draws);
  memset(&known, 0, sizeof known);
}
