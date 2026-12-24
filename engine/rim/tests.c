// What `tests.koji` calls: the parts that need no compositor and no GPU.
#include <string.h>
#include "damage.h"
#include "own.h"

void test_happened(const RimEvent *event, const uint8_t *text, size_t length) { happened(*event, (const char *)text, length); }

void test_changed(uint32_t at, const Shape *was) { damage_shape(at, was); }

// Left, top, right, bottom.
void test_damage(const Shape *shapes, const Draw *draws, size_t count, int32_t *into) {
  Area area = damage_find(shapes, draws, count);
  memcpy(into, &area, sizeof area);
  damage_done(draws, count);
}

