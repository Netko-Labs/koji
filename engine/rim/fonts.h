// Which file a family is in: `fonts.c` asks fontconfig, and remembers.
#pragma once
#include <stdint.h>

typedef struct {
  char path[1024];
  char name[128];  // the family as fontconfig spells it
  int32_t index;   // of the face in the file
} FontFile;

// The face nearest to a family, or with `letter` the one that has it and is nearest. -1 if there is no such
// family or no such letter. "sans-serif" and "monospace" are always something.
int32_t fonts_find(const char *family, uint32_t weight, uint32_t italic, uint32_t letter, FontFile *found);
