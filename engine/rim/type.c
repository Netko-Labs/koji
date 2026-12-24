#include "rim.h"

#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_MULTIPLE_MASTERS_H
#include FT_OUTLINE_H
#include FT_SIZES_H
#include <hb-ot.h>
#include <hb.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

#include "fonts.h"

#define FONTS 256
#define SIZES 16

typedef struct {
  FT_F26Dot6 size;
  FT_Size held;
} Size;

typedef struct {
  FontFile file;
  uint32_t weight, italic;
  hb_blob_t *blob;
  hb_face_t *face;
  hb_font_t *shaper;
  float units;
  // FreeType's, opened by the first glyph that is drawn.
  FT_Face drawer;
  Size sizes[SIZES];
  uint32_t next;
} Font;

static Font fonts[FONTS];
static uint32_t count;
static FT_Library library;
static hb_buffer_t *buffer;

static const hb_tag_t WGHT = HB_TAG('w', 'g', 'h', 't');

int32_t type_open(void) {
  if (buffer) return 0;
  if (FT_Init_FreeType(&library) != 0) {
    fprintf(stderr, "engine: FreeType does not start\n");
    return -1;
  }
  buffer = hb_buffer_create();
  return 0;
}

static int32_t open_font(const FontFile *file, uint32_t weight, uint32_t italic) {
  for (uint32_t i = 0; i < count; i++) {
    const Font *font = &fonts[i];
    if (font->weight == weight && font->italic == italic && font->file.index == file->index &&
        strcmp(font->file.path, file->path) == 0) {
      return (int32_t)i;
    }
  }
  if (count == FONTS) return -1;
  Font *font = &fonts[count];
  memset(font, 0, sizeof *font);
  font->blob = hb_blob_create_from_file_or_fail(file->path);
  if (!font->blob) return -1;
  font->file = *file;
  font->weight = weight;
  font->italic = italic;
  font->face = hb_face_create(font->blob, (unsigned)file->index);
  font->shaper = hb_font_create(font->face);
  font->units = (float)hb_face_get_upem(font->face);
  if (hb_ot_var_has_data(font->face)) hb_font_set_variation(font->shaper, WGHT, (float)weight);
  return (int32_t)count++;
}

int32_t type_font(const uint8_t *family, uint32_t weight, uint32_t italic) {
  FontFile file;
  if (fonts_find((const char *)family, weight, italic, 0, &file) != 0) return -1;
  return open_font(&file, weight, italic);
}

const char *type_name(uint32_t font) { return fonts[font].file.name; }

int32_t type_other(uint32_t font, uint32_t letter) {
  const Font *asking = &fonts[font];
  FontFile file;
  hb_codepoint_t glyph;
  if (hb_font_get_nominal_glyph(asking->shaper, letter, &glyph)) return (int32_t)font;
  if (fonts_find(asking->file.name, asking->weight, asking->italic, letter, &file) != 0) return -1;
  return open_font(&file, asking->weight, asking->italic);
}

void type_lines(uint32_t font, float *into) {
  hb_font_extents_t about = {0};
  hb_font_get_h_extents(fonts[font].shaper, &about);
  into[0] = (float)about.ascender / fonts[font].units;
  into[1] = (float)-about.descender / fonts[font].units;
  into[2] = (float)about.line_gap / fonts[font].units;
}

size_t type_shape(uint32_t font, uint32_t tabular, const uint8_t *text, size_t length, Glyph *into, size_t room) {
  const Font *with = &fonts[font];
  static const hb_feature_t figures = {HB_TAG('t', 'n', 'u', 'm'), 1, HB_FEATURE_GLOBAL_START, HB_FEATURE_GLOBAL_END};
  hb_buffer_clear_contents(buffer);
  hb_buffer_add_utf8(buffer, (const char *)text, (int)length, 0, (int)length);
  hb_buffer_guess_segment_properties(buffer);
  // Figures and signs belong to no script. Beside letters they are shaped as Latin, and alone they are to look
  // the same.
  if (hb_buffer_get_script(buffer) == HB_SCRIPT_INVALID) hb_buffer_set_script(buffer, HB_SCRIPT_LATIN);
  hb_shape(with->shaper, buffer, &figures, tabular ? 1 : 0);
  unsigned glyphs;
  const hb_glyph_info_t *info = hb_buffer_get_glyph_infos(buffer, &glyphs);
  const hb_glyph_position_t *place = hb_buffer_get_glyph_positions(buffer, &glyphs);
  if (glyphs > room) glyphs = (unsigned)room;
  for (unsigned i = 0; i < glyphs; i++) {
    into[i] = (Glyph){info[i].codepoint, info[i].cluster, (float)place[i].x_advance / with->units,
                      (float)place[i].x_offset / with->units, (float)place[i].y_offset / with->units};
  }
  return glyphs;
}

// What HarfBuzz does to Latin letters unasked. Fractions it makes around U+2044 only.
static const hb_tag_t unasked[] = {
    HB_TAG('r', 'v', 'r', 'n'), HB_TAG('l', 't', 'r', 'a'), HB_TAG('l', 't', 'r', 'm'), HB_TAG('c', 'c', 'm', 'p'),
    HB_TAG('l', 'o', 'c', 'l'), HB_TAG('r', 'l', 'i', 'g'), HB_TAG('c', 'a', 'l', 't'), HB_TAG('c', 'l', 'i', 'g'),
    HB_TAG('l', 'i', 'g', 'a'), HB_TAG('r', 'c', 'l', 't'), HB_TAG('c', 'u', 'r', 's'), HB_TAG('d', 'i', 's', 't'),
    HB_TAG('k', 'e', 'r', 'n'), HB_TAG('m', 'a', 'r', 'k'), HB_TAG('m', 'k', 'm', 'k'), HB_TAG('a', 'b', 'v', 'm'),
    HB_TAG('b', 'l', 'w', 'm'), HB_TAG('t', 'n', 'u', 'm'), 0};

static void mix(hb_face_t *face, hb_tag_t table, uint32_t tabular, const hb_codepoint_t *glyphs, uint8_t *into) {
  static const hb_tag_t scripts[] = {HB_TAG('l', 'a', 't', 'n'), HB_TAG('D', 'F', 'L', 'T'), 0};
  hb_tag_t features[sizeof unasked / sizeof *unasked];
  memcpy(features, unasked, sizeof unasked);
  if (!tabular) features[sizeof unasked / sizeof *unasked - 2] = 0;
  hb_set_t *ascii = hb_set_create(), *lookups = hb_set_create(), *before = hb_set_create(), *input = hb_set_create(),
           *after = hb_set_create(), *reached = hb_set_create();
  for (int i = 32; i < 127; i++) hb_set_add(ascii, glyphs[i]);
  hb_ot_layout_collect_lookups(face, table, scripts, NULL, features, lookups);
  for (hb_codepoint_t lookup = HB_SET_VALUE_INVALID; hb_set_next(lookups, &lookup);) {
    hb_set_clear(before), hb_set_clear(input), hb_set_clear(after);
    hb_ot_layout_lookup_collect_glyphs(face, table, lookup, before, input, after, NULL);
    hb_set_union(before, after);
    // A lookup is of no concern if it makes nothing of ASCII alone.
    if (table == HB_OT_TAG_GSUB) {
      hb_set_set(reached, ascii);
      hb_ot_layout_lookup_substitute_closure(face, lookup, reached);
      if (hb_set_is_equal(reached, ascii)) continue;
    } else {
      hb_set_set(reached, before);
      hb_set_intersect(reached, ascii);
      if (hb_set_is_empty(reached)) continue;
    }
    for (int i = 32; i < 127; i++) {
      if (hb_set_has(input, glyphs[i])) into[i] |= 3;
      if (hb_set_has(before, glyphs[i])) into[i] |= 2;
    }
  }
  hb_set_destroy(ascii), hb_set_destroy(lookups), hb_set_destroy(before), hb_set_destroy(input);
  hb_set_destroy(after), hb_set_destroy(reached);
}

void type_mixing(uint32_t font, uint32_t tabular, uint8_t *into) {
  const Font *with = &fonts[font];
  hb_codepoint_t glyphs[128] = {0};
  memset(into, 0, 128);
  for (int i = 32; i < 127; i++) {
    // What it lacks comes from another font, so it is never like the others.
    if (!hb_font_get_nominal_glyph(with->shaper, (hb_codepoint_t)i, &glyphs[i])) into[i] = 4;
  }
  mix(with->face, HB_OT_TAG_GSUB, tabular, glyphs, into);
  mix(with->face, HB_OT_TAG_GPOS, tabular, glyphs, into);
}

static int open_drawer(Font *font) {
  unsigned length;
  const char *bytes = hb_blob_get_data(font->blob, &length);
  if (FT_New_Memory_Face(library, (const FT_Byte *)bytes, length, font->file.index, &font->drawer) != 0) return -1;
  FT_MM_Var *axes;
  if (!FT_HAS_MULTIPLE_MASTERS(font->drawer) || FT_Get_MM_Var(font->drawer, &axes) != 0) return 0;
  FT_Fixed at[32];
  for (FT_UInt i = 0; i < axes->num_axis && i < 32; i++) {
    const FT_Fixed asked = (FT_Fixed)font->weight << 16;
    const FT_Var_Axis *axis = &axes->axis[i];
    at[i] = axis->tag != WGHT ? axis->def : asked < axis->minimum ? axis->minimum : asked > axis->maximum ? axis->maximum : asked;
  }
  if (axes->num_axis <= 32) FT_Set_Var_Design_Coordinates(font->drawer, axes->num_axis, at);
  FT_Done_MM_Var(library, axes);
  return 0;
}

// A size has the font's own program run for it, so the last ones are kept.
static int use_size(Font *font, float size) {
  const FT_F26Dot6 asked = (FT_F26Dot6)lroundf(size * 64);
  for (uint32_t i = 0; i < SIZES; i++) {
    if (font->sizes[i].held && font->sizes[i].size == asked) return FT_Activate_Size(font->sizes[i].held);
  }
  Size *slot = &font->sizes[font->next++ % SIZES];
  if (!slot->held && FT_New_Size(font->drawer, &slot->held) != 0) return -1;
  slot->size = asked;
  FT_Activate_Size(slot->held);
  return FT_Set_Char_Size(font->drawer, asked, asked, 72, 72);
}

size_t type_raster(uint32_t font, uint32_t glyph, float size, uint32_t shift, Raster *about, uint8_t *into, size_t room) {
  Font *with = &fonts[font];
  *about = (Raster){0};
  if ((!with->drawer && open_drawer(with) != 0) || use_size(with, size) != 0) return 0;
  // Hinted up and down and never sideways, which is what the target for LCDs means to both of its hinters. It
  // is drawn in grays all the same.
  if (FT_Load_Glyph(with->drawer, glyph, FT_LOAD_NO_BITMAP | FT_LOAD_TARGET_LCD) != 0) return 0;
  if (with->drawer->glyph->format != FT_GLYPH_FORMAT_OUTLINE) return 0;
  FT_Outline *outline = &with->drawer->glyph->outline;
  FT_Outline_Translate(outline, (FT_Pos)shift * 16, 0);
  FT_BBox box;
  FT_Outline_Get_CBox(outline, &box);
  box.xMin &= -64, box.yMin &= -64;
  box.xMax = (box.xMax + 63) & -64, box.yMax = (box.yMax + 63) & -64;
  const uint32_t w = (uint32_t)((box.xMax - box.xMin) >> 6), h = (uint32_t)((box.yMax - box.yMin) >> 6);
  if (w == 0 || h == 0 || (size_t)w * h > room) return 0;
  FT_Outline_Translate(outline, -box.xMin, -box.yMin);
  memset(into, 0, (size_t)w * h);
  FT_Bitmap bitmap = {.rows = h, .width = w, .pitch = (int)w, .buffer = into, .num_grays = 256,
                      .pixel_mode = FT_PIXEL_MODE_GRAY};
  if (FT_Outline_Get_Bitmap(library, outline, &bitmap) != 0) return 0;
  *about = (Raster){(int32_t)(box.xMin >> 6), (int32_t)(box.yMax >> 6), w, h};
  return (size_t)w * h;
}
