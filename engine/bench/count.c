// How many instructions this program has run, without the kernel's. 0 where nobody may count them.
#include <linux/perf_event.h>
#include <stdint.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

int64_t bench_count(void) {
  static int file = -2;
  if (file == -2) {
    struct perf_event_attr about;
    memset(&about, 0, sizeof about);
    about.type = PERF_TYPE_HARDWARE;
    about.size = sizeof about;
    about.config = PERF_COUNT_HW_INSTRUCTIONS;
    about.exclude_kernel = 1;
    about.exclude_hv = 1;
    file = (int)syscall(SYS_perf_event_open, &about, 0, -1, -1, 0);
  }
  int64_t count = 0;
  if (file < 0 || read(file, &count, sizeof count) != sizeof count) return 0;
  return count;
}
