#include "fonts.h"

#include <fcntl.h>
#include <fontconfig/fontconfig.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

// Starting fontconfig takes 9 ms with 700 fonts. Its answers are kept in a file, for as long as nothing it
// would read has changed.
#define ROOM 65536
static char kept[ROOM + 1024];
static size_t used;
static int known;

static uint64_t mix(uint64_t sum, const void *bytes, size_t count) {
  for (size_t i = 0; i < count; i++) sum = (sum ^ ((const uint8_t *)bytes)[i]) * 0x100000001b3;
  return sum;
}

static uint64_t mix_place(uint64_t sum, const char *path) {
  struct stat about = {0};
  if (stat(path, &about) != 0) return mix(sum, "-", 1);
  sum = mix(sum, &about.st_mtim.tv_sec, sizeof about.st_mtim.tv_sec);
  return mix(sum, &about.st_mtim.tv_nsec, sizeof about.st_mtim.tv_nsec);
}

// Of all that decides what fontconfig says.
static uint64_t stamp(void) {
  static const char *const names[] = {"FONTCONFIG_FILE", "FONTCONFIG_PATH", "FONTCONFIG_SYSROOT", "XDG_CONFIG_HOME",
                                      "XDG_DATA_HOME",   "HOME",            "LC_ALL",             "LC_CTYPE",
                                      "LANG"};
  static const char *const places[] = {"/etc/fonts/fonts.conf", "/etc/fonts/conf.d", "/usr/lib/fontconfig/cache",
                                       "/var/cache/fontconfig", "/usr/share/fonts", "/usr/local/share/fonts"};
  static const char *const own[] = {".cache/fontconfig", ".config/fontconfig", ".config/fontconfig/fonts.conf",
                                    ".local/share/fonts", ".fonts"};
  uint64_t sum = mix(0xcbf29ce484222325, "koji fonts 1", 12);
  for (size_t i = 0; i < sizeof names / sizeof *names; i++) {
    const char *value = getenv(names[i]);
    if (value) sum = mix(sum, value, strlen(value));
    sum = mix(sum, "|", 1);
  }
  for (size_t i = 0; i < sizeof places / sizeof *places; i++) sum = mix_place(sum, places[i]);
  const char *home = getenv("HOME");
  for (size_t i = 0; home && i < sizeof own / sizeof *own; i++) {
    char path[1024];
    snprintf(path, sizeof path, "%s/%s", home, own[i]);
    sum = mix_place(sum, path);
  }
  return sum;
}

static int cache_path(char *into, size_t room, const char *name) {
  const char *cache = getenv("XDG_CACHE_HOME"), *home = getenv("HOME");
  int length;
  if (cache && *cache == '/') length = snprintf(into, room, "%s/koji%s", cache, name);
  else if (home && *home == '/') length = snprintf(into, room, "%s/.cache/koji%s", home, name);
  else return 0;
  return length > 0 && (size_t)length < room;
}

static void load(void) {
  char path[1024], first[32];
  known = 1;
  const int size = snprintf(first, sizeof first, "%016llx\n", (unsigned long long)stamp());
  if (cache_path(path, sizeof path, "/fonts")) {
    const int file = open(path, O_RDONLY | O_CLOEXEC);
    if (file >= 0) {
      const ssize_t count = read(file, kept, ROOM);
      close(file);
      if (count >= size && memcmp(kept, first, (size_t)size) == 0) {
        used = (size_t)count;
        while (used > 0 && kept[used - 1] != '\n') used -= 1;
        kept[used] = 0;
        return;
      }
    }
  }
  memcpy(kept, first, (size_t)size + 1);
  used = (size_t)size;
}

static void save(void) {
  char folder[1024], path[1024], fresh[1024], name[48];
  snprintf(name, sizeof name, "/fonts.%d", (int)getpid());
  if (!cache_path(folder, sizeof folder, "") || !cache_path(path, sizeof path, "/fonts")) return;
  if (!cache_path(fresh, sizeof fresh, name)) return;
  char *const last = strrchr(folder, '/');
  *last = 0;
  mkdir(folder, 0700);
  *last = '/';
  mkdir(folder, 0755);
  const int file = open(fresh, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
  if (file < 0) return;
  const int whole = write(file, kept, used) == (ssize_t)used;
  close(file);
  if (!whole || rename(fresh, path) != 0) unlink(fresh);
}

// A line is what was asked, and after tabs the face, the family and the path. No path: there is none. A file
// that is gone is forgotten.
static int recall(const char *asked, FontFile *found) {
  const size_t length = strlen(asked);
  for (char *line = strchr(kept, '\n') + 1; *line; line = strchr(line, '\n') + 1) {
    if (strncmp(line, asked, length) != 0) continue;
    memset(found, 0, sizeof *found);
    if (sscanf(line + length, "%d\t%127[^\t]\t%1023[^\n]", &found->index, found->name, found->path) != 3) return -1;
    if (access(found->path, R_OK) == 0) return 1;
    const char *next = strchr(line, '\n') + 1;
    memmove(line, next, strlen(next) + 1);
    used = strlen(kept);
    return 0;
  }
  return 0;
}

static int ask(const char *family, uint32_t weight, uint32_t italic, uint32_t letter, FontFile *found) {
  FcPattern *wanted = FcPatternCreate();
  FcPatternAddString(wanted, FC_FAMILY, (const FcChar8 *)family);
  FcPatternAddInteger(wanted, FC_WEIGHT, FcWeightFromOpenType((int)weight));
  FcPatternAddInteger(wanted, FC_SLANT, italic ? FC_SLANT_ITALIC : FC_SLANT_ROMAN);
  FcPatternAddBool(wanted, FC_OUTLINE, FcTrue);
  if (letter) {
    FcCharSet *letters = FcCharSetCreate();
    FcCharSetAddChar(letters, letter);
    FcPatternAddCharSet(wanted, FC_CHARSET, letters);
    FcPatternAddBool(wanted, FC_COLOR, FcFalse);
    FcCharSetDestroy(letters);
  }
  FcConfigSubstitute(NULL, wanted, FcMatchPattern);
  FcDefaultSubstitute(wanted);
  FcResult result;
  FcPattern *match = FcFontMatch(NULL, wanted, &result);
  FcPatternDestroy(wanted);
  if (!match) return -1;
  int good = letter != 0 || strcmp(family, "sans-serif") == 0 || strcmp(family, "monospace") == 0;
  FcChar8 *name = NULL, *path = NULL, *other;
  for (int i = 0; !good && FcPatternGetString(match, FC_FAMILY, i, &other) == FcResultMatch; i++) {
    good = FcStrCmpIgnoreCase(other, (const FcChar8 *)family) == 0;
  }
  if (letter) {
    FcCharSet *letters;
    FcBool color = FcFalse;
    FcPatternGetBool(match, FC_COLOR, 0, &color);
    good = !color && FcPatternGetCharSet(match, FC_CHARSET, 0, &letters) == FcResultMatch &&
           FcCharSetHasChar(letters, letter);
  }
  good = good && FcPatternGetString(match, FC_FAMILY, 0, &name) == FcResultMatch &&
         FcPatternGetString(match, FC_FILE, 0, &path) == FcResultMatch && strlen((char *)path) < sizeof found->path;
  if (good) {
    memset(found, 0, sizeof *found);
    snprintf(found->name, sizeof found->name, "%s", (char *)name);
    snprintf(found->path, sizeof found->path, "%s", (char *)path);
    FcPatternGetInteger(match, FC_INDEX, 0, &found->index);
    found->index &= 0xffff;  // above it is the number of an instance, and the weight says that already
  }
  FcPatternDestroy(match);
  return good ? 0 : -1;
}

int32_t fonts_find(const char *family, uint32_t weight, uint32_t italic, uint32_t letter, FontFile *found) {
  char asked[256];
  if (strpbrk(family, "\t\n") || strlen(family) > 200) return -1;
  snprintf(asked, sizeof asked, "%s\t%u\t%u\t%x\t", family, weight, italic, letter);
  if (!known) load();
  const int had = recall(asked, found);
  if (had != 0) return had > 0 ? 0 : -1;
  const int none = ask(family, weight, italic, letter, found);
  char line[1536];
  const int size = none ? snprintf(line, sizeof line, "%s-\n", asked)
                        : snprintf(line, sizeof line, "%s%d\t%s\t%s\n", asked, found->index, found->name, found->path);
  if (used + (size_t)size < ROOM) {
    memcpy(kept + used, line, (size_t)size + 1);
    used += (size_t)size;
    save();
  }
  return none;
}
