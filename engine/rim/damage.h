// What part of the window is not what it was: whole pixels, from the left top one up to and without the right bottom one.
#pragma once
#include <math.h>
#include <stdbool.h>
#include "rim.h"

typedef struct {
  int32_t left, top, right, bottom;
} Area;

static inline bool area_empty(Area a) { return a.left >= a.right || a.top >= a.bottom; }
static inline int32_t least(int32_t a, int32_t b) { return a < b ? a : b; }
static inline int32_t most(int32_t a, int32_t b) { return a > b ? a : b; }

static inline Area area_both(Area a, Area b) {
  if (area_empty(a)) return b;
  if (area_empty(b)) return a;
  return (Area){least(a.left, b.left), least(a.top, b.top), most(a.right, b.right), most(a.bottom, b.bottom)};
}
static inline Area area_common(Area a, Area b) {
  return (Area){most(a.left, b.left), most(a.top, b.top), least(a.right, b.right), least(a.bottom, b.bottom)};
}

// The pixels whose middles are inside.
static inline Area area_of(float left, float top, float right, float bottom) {
  const float far = 1 << 20;
  return (Area){(int32_t)ceilf(fmaxf(left, -far) - 0.5f), (int32_t)ceilf(fmaxf(top, -far) - 0.5f), (int32_t)ceilf(fminf(right, far) - 0.5f),
                (int32_t)ceilf(fminf(bottom, far) - 0.5f)};
}
static inline Area area_cut(const Draw *draw) { return area_of(draw->left, draw->top, draw->right, draw->bottom); }

// Where a shape draws, and a pixel around it for being put on whole ones.
static inline Area area_shape(const Shape *shape, const Draw *draw) {
  float more = 1 + (shape->kind == SHAPE_SHADOW ? ceilf(3 * shape->border) : 0);
  float x = shape->x + draw->dx, y = shape->y + draw->dy;
  return area_common(area_of(x - more, y - more, x + shape->w + more, y + shape->h + more), area_cut(draw));
}

// damage.c

// A shape is about to be another, and was this.
void damage_shape(uint32_t at, const Shape *was);
// Everything that may differ since `damage_done`, if `draws` is drawn. `shapes` are as they are now.
Area damage_find(const Shape *shapes, const Draw *draws, size_t count);
// `draws` is on its way, and what comes next is compared to it.
void damage_done(const Draw *draws, size_t count);
void damage_close(void);
