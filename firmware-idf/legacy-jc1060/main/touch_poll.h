#pragma once
/* The GT911 poll (display_touch.c), shared by the deck screen's Rust and the load screen. */
#include <stdint.h>

/* ruzina_touch_poll's answer when the chip has no new scan since the last poll (status
 * bit 7 clear) or the read failed: the finger is where it was, not lifted. */
#define TOUCH_UNCHANGED 0xffu

/* One poll: the reported point count (0..5) with the first point in raw and panel
 * coordinates, or TOUCH_UNCHANGED; failed transfers are added to `errors`. */
unsigned ruzina_touch_poll(unsigned *raw_x, unsigned *raw_y, unsigned *x, unsigned *y, uint32_t *errors);
