// The shapes and letters on the GPU.
#include <stdlib.h>
#include <string.h>
#include "damage.h"
#include "gpu.h"

static struct {
  Shared shared;
  Shape *all;  // the same again, because reading what is shared with the GPU is slow
  size_t room;
} list;

static bool make_room(size_t count) {
  if (count <= list.room) return true;
  size_t room = list.room ? list.room : 4096;
  while (room < count) room *= 2;
  Shape *all = realloc(list.all, room * sizeof(Shape));
  if (!all) return false;
  memset(all + list.room, 0, (room - list.room) * sizeof(Shape));
  list.all = all;
  Shared next = {0};
  if (!shared_open(&next, room * sizeof(Shape), VK_BUFFER_USAGE_VERTEX_BUFFER_BIT)) {
    shared_close(&next);
    return false;
  }
  memcpy(next.at, all, room * sizeof(Shape));
  if (list.shared.buffer) shared_close(&list.shared);
  list.shared = next;
  list.room = room;
  return true;
}

static bool same(const Shape *a, const Shape *b) {
  uint64_t x[5], y[5];
  _Static_assert(sizeof x == sizeof(Shape), "a shape is five words");
  memcpy(x, a, sizeof x);
  memcpy(y, b, sizeof y);
  return ((x[0] ^ y[0]) | (x[1] ^ y[1]) | (x[2] ^ y[2]) | (x[3] ^ y[3]) | (x[4] ^ y[4])) == 0;
}

void rim_shapes(uint32_t first, const Shape *shapes, size_t count) {
  if (gpu_opened()) return;
  frame_finish();
  if (!make_room(first + count)) {
    sorry("no memory for the shapes");
    return;
  }
  Shape *shared = list.shared.at;
  for (size_t i = 0; i < count; i++) {
    uint32_t at = first + (uint32_t)i;
    Shape *was = &list.all[at];
    if (same(was, &shapes[i])) continue;
    damage_shape(at, was);
    *was = shapes[i];
    shared[at] = shapes[i];
  }
}

void rim_glyph(uint32_t x, uint32_t y, uint32_t w, uint32_t h, const uint8_t *coverage) {
  if (x + w > ATLAS || y + h > ATLAS || gpu_opened()) return;
  frame_finish();
  uint8_t *into = (uint8_t *)gpu.atlas.at + (size_t)y * ATLAS + x;
  for (uint32_t row = 0; row < h; row++) memcpy(into + (size_t)row * ATLAS, coverage + (size_t)row * w, w);
}

VkBuffer shapes_buffer(size_t count) { return make_room(count) ? list.shared.buffer : NULL; }

const Shape *shapes_all(void) { return list.all; }

void shapes_close(void) {
  if (list.shared.buffer) shared_close(&list.shared);
  free(list.all);
  damage_close();
  memset(&list, 0, sizeof list);
}
