/* Frame layout v1 as seen by C; must match `frame.rs` and its `frame_layout_is_pinned` test.
 * Checked by scripts/check.sh with `cc -fsyntax-only`. */

#include <stddef.h>

#include "rokan_term.h"

_Static_assert(sizeof(void *) == 8, "layout v1 is defined for 64-bit targets");
_Static_assert(ROKAN_FRAME_LAYOUT_VERSION == 1, "layout version");

_Static_assert(sizeof(RokanCell) == 20, "RokanCell size");
_Static_assert(offsetof(RokanCell, ch) == 0, "RokanCell.ch");
_Static_assert(offsetof(RokanCell, fg) == 4, "RokanCell.fg");
_Static_assert(offsetof(RokanCell, bg) == 8, "RokanCell.bg");
_Static_assert(offsetof(RokanCell, flags) == 12, "RokanCell.flags");
_Static_assert(offsetof(RokanCell, extra) == 16, "RokanCell.extra");

_Static_assert(sizeof(RokanCellExtra) == 16, "RokanCellExtra size");
_Static_assert(offsetof(RokanCellExtra, zerowidth_offset) == 0, "RokanCellExtra.zerowidth_offset");
_Static_assert(offsetof(RokanCellExtra, zerowidth_len) == 4, "RokanCellExtra.zerowidth_len");
_Static_assert(offsetof(RokanCellExtra, link) == 8, "RokanCellExtra.link");
_Static_assert(offsetof(RokanCellExtra, underline_color) == 12, "RokanCellExtra.underline_color");

_Static_assert(sizeof(RokanLink) == 8, "RokanLink size");
_Static_assert(offsetof(RokanLink, uri_offset) == 0, "RokanLink.uri_offset");
_Static_assert(offsetof(RokanLink, uri_len) == 4, "RokanLink.uri_len");

_Static_assert(sizeof(RokanCursor) == 6, "RokanCursor size");
_Static_assert(offsetof(RokanCursor, col) == 0, "RokanCursor.col");
_Static_assert(offsetof(RokanCursor, row) == 2, "RokanCursor.row");
_Static_assert(offsetof(RokanCursor, shape) == 4, "RokanCursor.shape");
_Static_assert(offsetof(RokanCursor, blinking) == 5, "RokanCursor.blinking");

_Static_assert(sizeof(RokanFrame) == 104, "RokanFrame size");
_Static_assert(offsetof(RokanFrame, layout_version) == 0, "RokanFrame.layout_version");
_Static_assert(offsetof(RokanFrame, cols) == 4, "RokanFrame.cols");
_Static_assert(offsetof(RokanFrame, rows) == 6, "RokanFrame.rows");
_Static_assert(offsetof(RokanFrame, generation) == 8, "RokanFrame.generation");
_Static_assert(offsetof(RokanFrame, row_generations) == 16, "RokanFrame.row_generations");
_Static_assert(offsetof(RokanFrame, cells) == 24, "RokanFrame.cells");
_Static_assert(offsetof(RokanFrame, extras) == 32, "RokanFrame.extras");
_Static_assert(offsetof(RokanFrame, extras_len) == 40, "RokanFrame.extras_len");
_Static_assert(offsetof(RokanFrame, links) == 48, "RokanFrame.links");
_Static_assert(offsetof(RokanFrame, links_len) == 56, "RokanFrame.links_len");
_Static_assert(offsetof(RokanFrame, strings) == 64, "RokanFrame.strings");
_Static_assert(offsetof(RokanFrame, strings_len) == 72, "RokanFrame.strings_len");
_Static_assert(offsetof(RokanFrame, cursor) == 76, "RokanFrame.cursor");
_Static_assert(offsetof(RokanFrame, mode) == 84, "RokanFrame.mode");
_Static_assert(offsetof(RokanFrame, display_offset) == 88, "RokanFrame.display_offset");
_Static_assert(offsetof(RokanFrame, history_size) == 92, "RokanFrame.history_size");
_Static_assert(offsetof(RokanFrame, background) == 96, "RokanFrame.background");
_Static_assert(offsetof(RokanFrame, cursor_color) == 100, "RokanFrame.cursor_color");
