// The tables of the protocols this speaks. `protocols/` is what `wayland-scanner` makes of wayland-protocols 1.45's.
#include <wayland-util.h>
#include "protocols/xdg-shell.c"
#include "protocols/xdg-decoration-unstable-v1.c"
#include "protocols/viewporter.c"
#include "protocols/fractional-scale-v1.c"
#include "protocols/linux-dmabuf-v1.c"
#include "protocols/cursor-shape-v1.c"

// cursor-shape names it for tablets, which nobody here asks for.
const struct wl_interface zwp_tablet_tool_v2_interface = {"zwp_tablet_tool_v2", 1, 0, NULL, 0, NULL};
