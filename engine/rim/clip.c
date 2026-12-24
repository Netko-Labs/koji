// The clipboard. Until it is written, nothing is copied and there is nothing to paste: these give way to any
// other of the same name.
#include "rim.h"

__attribute__((weak)) void rim_copy(const uint8_t *text, size_t length) { (void)text, (void)length; }
__attribute__((weak)) void rim_paste(void) {}
