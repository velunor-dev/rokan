/* rokan_term.h: C interface of rokan-term for the native (Swift) views. Hand-written; it must
 * match crates/term/src/ffi.rs and crates/term/src/frame.rs (tests/ffi.rs and tests/ffi_layout.c
 * check the key values and the frame layout).
 *
 * Handles and preconditions
 * - A `RokanTerm *` comes from the Rust side (`ffi::into_raw`) or from `rokan_term_retain`, and the
 *   caller holds one reference for every call. `rokan_term_release` drops one reference; the
 *   terminal is freed when the last one goes. Releasing does not close the terminal.
 * - Byte inputs are `len` readable bytes, or `NULL` with `len == 0` (an empty string).
 * - A `NULL` handle makes a call do nothing and return `false` / `NULL`. `NULL` with a non-zero
 *   length, or an enum value not listed here, is an invalid call: nothing happens and the call
 *   returns `false` / `NULL`. Invalid (non-NULL) pointers cannot be detected and break the contract.
 * - Text is UTF-8; invalid sequences are replaced with U+FFFD.
 * - No panic crosses this boundary: a panic inside a call makes it return `false` / `NULL`.
 * - Input calls (key, text, paste, insert, focus, mouse, wheel) must come from one thread; calls
 *   from several threads may reach the remote side in a different order than they were made.
 * - Once the remote side no longer takes input (a local child exited or hung up, or the session
 *   ended), key, text, paste, insert and mouse return `false`; the last frame stays acquirable
 *   until close.
 *
 * Frames
 * - `rokan_term_acquire` returns a new reference to the latest published frame; release every
 *   frame with `rokan_frame_release`, on any thread, also after the terminal is gone. A frame is
 *   immutable and every pointer in it stays valid until it is released.
 * - Closing the terminal (from the Rust side) does not wait for its background threads. After
 *   close, `rokan_term_acquire` returns `NULL`; frames already acquired stay valid until released.
 * - `cells` holds `rows * cols` cells row by row from the top of the viewport. `row_generations[r]`
 *   is the `generation` of the frame in which row `r` last changed.
 * - `RokanCell.extra` and `RokanCellExtra.link` are 1-based indices into `extras` and `links`;
 *   0 means none. `zerowidth_*` and `uri_*` are byte ranges of UTF-8 in `strings`.
 * - Colors are 0x00RRGGBB. `underline_color == ROKAN_COLOR_FOLLOW_FOREGROUND` means the cell's
 *   foreground.
 * - A hidden cursor, or one outside the viewport, is `col = 0, row = 0, shape =
 *   ROKAN_CURSOR_HIDDEN`. `display_offset` is how many lines the viewport is scrolled back;
 *   `history_size` is the number of scrollback lines.
 *
 * Frame waker
 * - `rokan_term_set_waker` registers `wake(ctx)`, called when a new frame is published after the
 *   last `rokan_term_acquire`: once per acquire, so a view that acquires on every wake sees every
 *   change. It runs on whichever thread publishes: a background thread of the terminal, or the
 *   caller's own thread inside a call that publishes (the Rust side's feed and the mock's writes,
 *   and calls here such as `rokan_term_resize`). The call runs under a small lock of its own; once a
 *   call that clears it (`wake == NULL`) or replaces it returns, the old callback is not running and
 *   is never called again, so its `ctx` may be freed.
 * - Close (from the Rust side, possibly several times or from several threads at once) calls the
 *   registered callback once more, on a closing thread, then drops it: an idle view learns of the
 *   close (`rokan_term_is_closed` is true from then on and `rokan_term_acquire` returns `NULL`).
 *   This close notification runs at most once and before any close returns; a frame wake that
 *   races the close is skipped once the terminal is closed. After any close has returned, the
 *   callback is never called again, and one set after close is never called. The callback must
 *   not call any function of this interface for the same terminal.
 *
 * Strings
 * - A `RokanString` is UTF-8 that may contain NUL and has no terminator; `ptr == NULL` means none.
 *   Free every returned string with `rokan_string_free`.
 *
 * Coordinates are viewport cells, `col` and `row` from 0. Layout v1 assumes a 64-bit target. */

#ifndef ROKAN_TERM_H
#define ROKAN_TERM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define ROKAN_FRAME_LAYOUT_VERSION 1

#define ROKAN_CELL_BOLD (1u << 0)
#define ROKAN_CELL_ITALIC (1u << 1)
#define ROKAN_CELL_UNDERLINE (1u << 2)
#define ROKAN_CELL_DOUBLE_UNDERLINE (1u << 3)
#define ROKAN_CELL_UNDERCURL (1u << 4)
#define ROKAN_CELL_DOTTED_UNDERLINE (1u << 5)
#define ROKAN_CELL_DASHED_UNDERLINE (1u << 6)
#define ROKAN_CELL_STRIKEOUT (1u << 7)
#define ROKAN_CELL_DIM (1u << 8)
#define ROKAN_CELL_HIDDEN (1u << 9)
#define ROKAN_CELL_WIDE (1u << 10)
#define ROKAN_CELL_WIDE_SPACER (1u << 11)
#define ROKAN_CELL_LEADING_WIDE_SPACER (1u << 12)
#define ROKAN_CELL_SELECTED (1u << 13)
#define ROKAN_CELL_SEARCH_MATCH (1u << 14)
#define ROKAN_CELL_SEARCH_FOCUSED (1u << 15)
#define ROKAN_CELL_HYPERLINK (1u << 16)

#define ROKAN_MODE_ALT_SCREEN (1u << 0)
#define ROKAN_MODE_MOUSE_REPORTING (1u << 1)
#define ROKAN_MODE_BRACKETED_PASTE (1u << 2)
#define ROKAN_MODE_FOCUS_REPORTING (1u << 3)
#define ROKAN_MODE_APP_CURSOR (1u << 4)

#define ROKAN_COLOR_FOLLOW_FOREGROUND 0xFFFFFFFFu

#define ROKAN_MOD_SHIFT (1u << 0)
#define ROKAN_MOD_CTRL (1u << 1)
#define ROKAN_MOD_ALT (1u << 2)
#define ROKAN_MOD_SUPER (1u << 3)

enum {
    ROKAN_CURSOR_HIDDEN = 0,
    ROKAN_CURSOR_BLOCK = 1,
    ROKAN_CURSOR_UNDERLINE = 2,
    ROKAN_CURSOR_BEAM = 3,
    ROKAN_CURSOR_HOLLOW_BLOCK = 4,
};

enum {
    ROKAN_LOCATION_STANDARD = 0,
    ROKAN_LOCATION_LEFT = 1,
    ROKAN_LOCATION_RIGHT = 2,
    ROKAN_LOCATION_NUMPAD = 3,
};

enum {
    ROKAN_STATE_PRESSED = 0,
    ROKAN_STATE_RELEASED = 1,
};

enum {
    ROKAN_BUTTON_LEFT = 0,
    ROKAN_BUTTON_MIDDLE = 1,
    ROKAN_BUTTON_RIGHT = 2,
    ROKAN_BUTTON_NONE = 3,
};

enum {
    ROKAN_ACTION_PRESS = 0,
    ROKAN_ACTION_RELEASE = 1,
    ROKAN_ACTION_MOVE = 2,
};

enum {
    ROKAN_SELECT_SIMPLE = 0,
    ROKAN_SELECT_BLOCK = 1,
    ROKAN_SELECT_SEMANTIC = 2,
    ROKAN_SELECT_LINES = 3,
};

enum {
    ROKAN_SIDE_LEFT = 0,
    ROKAN_SIDE_RIGHT = 1,
};

enum {
    ROKAN_KEY_ALT = 1,
    ROKAN_KEY_ARROW_DOWN = 2,
    ROKAN_KEY_ARROW_LEFT = 3,
    ROKAN_KEY_ARROW_RIGHT = 4,
    ROKAN_KEY_ARROW_UP = 5,
    ROKAN_KEY_AUDIO_VOLUME_DOWN = 6,
    ROKAN_KEY_AUDIO_VOLUME_MUTE = 7,
    ROKAN_KEY_AUDIO_VOLUME_UP = 8,
    ROKAN_KEY_BACKSPACE = 9,
    ROKAN_KEY_CAPS_LOCK = 10,
    ROKAN_KEY_CONTEXT_MENU = 11,
    ROKAN_KEY_CONTROL = 12,
    ROKAN_KEY_COPY = 13,
    ROKAN_KEY_DELETE = 14,
    ROKAN_KEY_END = 15,
    ROKAN_KEY_ENTER = 16,
    ROKAN_KEY_ESCAPE = 17,
    ROKAN_KEY_F1 = 18,
    ROKAN_KEY_F10 = 19,
    ROKAN_KEY_F11 = 20,
    ROKAN_KEY_F12 = 21,
    ROKAN_KEY_F13 = 22,
    ROKAN_KEY_F14 = 23,
    ROKAN_KEY_F15 = 24,
    ROKAN_KEY_F16 = 25,
    ROKAN_KEY_F17 = 26,
    ROKAN_KEY_F18 = 27,
    ROKAN_KEY_F19 = 28,
    ROKAN_KEY_F2 = 29,
    ROKAN_KEY_F20 = 30,
    ROKAN_KEY_F21 = 31,
    ROKAN_KEY_F22 = 32,
    ROKAN_KEY_F23 = 33,
    ROKAN_KEY_F24 = 34,
    ROKAN_KEY_F25 = 35,
    ROKAN_KEY_F26 = 36,
    ROKAN_KEY_F27 = 37,
    ROKAN_KEY_F28 = 38,
    ROKAN_KEY_F29 = 39,
    ROKAN_KEY_F3 = 40,
    ROKAN_KEY_F30 = 41,
    ROKAN_KEY_F31 = 42,
    ROKAN_KEY_F32 = 43,
    ROKAN_KEY_F33 = 44,
    ROKAN_KEY_F34 = 45,
    ROKAN_KEY_F35 = 46,
    ROKAN_KEY_F4 = 47,
    ROKAN_KEY_F5 = 48,
    ROKAN_KEY_F6 = 49,
    ROKAN_KEY_F7 = 50,
    ROKAN_KEY_F8 = 51,
    ROKAN_KEY_F9 = 52,
    ROKAN_KEY_HOME = 53,
    ROKAN_KEY_HYPER = 54,
    ROKAN_KEY_INSERT = 55,
    ROKAN_KEY_MEDIA_FAST_FORWARD = 56,
    ROKAN_KEY_MEDIA_PAUSE = 57,
    ROKAN_KEY_MEDIA_PLAY = 58,
    ROKAN_KEY_MEDIA_PLAY_PAUSE = 59,
    ROKAN_KEY_MEDIA_RECORD = 60,
    ROKAN_KEY_MEDIA_REWIND = 61,
    ROKAN_KEY_MEDIA_STOP = 62,
    ROKAN_KEY_MEDIA_TRACK_NEXT = 63,
    ROKAN_KEY_MEDIA_TRACK_PREVIOUS = 64,
    ROKAN_KEY_META = 65,
    ROKAN_KEY_NUM_LOCK = 66,
    ROKAN_KEY_PAGE_DOWN = 67,
    ROKAN_KEY_PAGE_UP = 68,
    ROKAN_KEY_PASTE = 69,
    ROKAN_KEY_PAUSE = 70,
    ROKAN_KEY_PRINT_SCREEN = 71,
    ROKAN_KEY_SCROLL_LOCK = 72,
    ROKAN_KEY_SHIFT = 73,
    ROKAN_KEY_SPACE = 74,
    ROKAN_KEY_SUPER = 75,
    ROKAN_KEY_TAB = 76,
};

typedef struct RokanTerm RokanTerm;

typedef struct RokanTermSize {
    uint16_t cols, rows, cell_width, cell_height;
} RokanTermSize;

typedef struct RokanCell {
    uint32_t ch;
    uint32_t fg;
    uint32_t bg;
    uint32_t flags;
    uint32_t extra;
} RokanCell;

typedef struct RokanCellExtra {
    uint32_t zerowidth_offset;
    uint32_t zerowidth_len;
    uint32_t link;
    uint32_t underline_color;
} RokanCellExtra;

typedef struct RokanLink {
    uint32_t uri_offset;
    uint32_t uri_len;
} RokanLink;

typedef struct RokanCursor {
    uint16_t col;
    uint16_t row;
    uint8_t shape;
    uint8_t blinking;
} RokanCursor;

typedef struct RokanFrame {
    uint32_t layout_version;
    uint16_t cols;
    uint16_t rows;
    uint64_t generation;
    const uint64_t *row_generations;
    const RokanCell *cells;
    const RokanCellExtra *extras;
    uint32_t extras_len;
    const RokanLink *links;
    uint32_t links_len;
    const uint8_t *strings;
    uint32_t strings_len;
    RokanCursor cursor;
    uint32_t mode;
    uint32_t display_offset;
    uint32_t history_size;
    uint32_t background;
    uint32_t cursor_color;
} RokanFrame;

typedef struct RokanString {
    uint8_t *ptr;
    size_t len;
} RokanString;

/* `named_key` is a ROKAN_KEY_* value, or 0 for a character key: then `chars` is the key with
 * modifiers applied and `chars_unmodified` the key without them. `text` is the text the key
 * produces with all modifiers; `NULL` means none and a non-NULL pointer with length 0 means empty
 * text. `mods` is ROKAN_MOD_* bits, `location` ROKAN_LOCATION_*, `state` ROKAN_STATE_*; `repeat`
 * is non-zero for an auto-repeated press. */
typedef struct RokanKeyEvent {
    uint32_t named_key;
    const uint8_t *chars;
    size_t chars_len;
    const uint8_t *chars_unmodified;
    size_t chars_unmodified_len;
    const uint8_t *text;
    size_t text_len;
    uint32_t mods;
    uint8_t location;
    uint8_t state;
    uint8_t repeat;
} RokanKeyEvent;

/* `button` is ROKAN_BUTTON_*, `action` ROKAN_ACTION_*, `mods` ROKAN_MOD_* bits. */
typedef struct RokanMouseEvent {
    uint8_t button;
    uint8_t action;
    uint16_t col;
    uint16_t row;
    uint32_t mods;
} RokanMouseEvent;

void rokan_term_retain(RokanTerm *t);
void rokan_term_release(RokanTerm *t);
const RokanFrame *rokan_term_acquire(RokanTerm *t);
bool rokan_term_is_closed(RokanTerm *t);
void rokan_frame_release(const RokanFrame *f);
void rokan_term_set_waker(RokanTerm *t, void (*wake)(void *ctx), void *ctx);

/* Bounds, padding and cell dimensions are in points. Writes the grid and rounded cell pixels to out.
 * Returns false without writing for NULL out, NaN inputs, nonpositive bounds or scale, or a cell
 * dimension that rounds to less than one pixel. */
bool rokan_term_fit(double width, double height, double padding, double scale, double cell_width, double cell_height, RokanTermSize *out);

/* Resizes the grid (at least 2 columns and 1 row) and sends the new size to the remote side. Cell
 * sizes are in pixels. */
void rokan_term_resize(RokanTerm *t, uint16_t cols, uint16_t rows, uint16_t cell_w, uint16_t cell_h);

/* Scrolls the viewport; positive `lines` moves towards older output. */
void rokan_term_scroll(RokanTerm *t, int32_t lines);

void rokan_term_scroll_to_bottom(RokanTerm *t);

/* Scrolls the nearest shell prompt (marked by OSC 133;A) in the history to the top of the viewport;
 * returns whether the viewport moved. `forward = false` looks above the viewport's top row and stays
 * put without one; `forward = true` looks at the history rows below it and scrolls to the newest
 * output without one. */
bool rokan_term_jump_prompt(RokanTerm *t, bool forward);

/* Encodes a key event and sends it; returns whether bytes were queued for the remote side. */
bool rokan_term_key(RokanTerm *t, const RokanKeyEvent *event);

/* Sends committed text (for example from an input method); more than one character is sent as a
 * paste. Returns whether bytes were queued. */
bool rokan_term_text(RokanTerm *t, const uint8_t *ptr, size_t len);

/* Sends pasted text, bracketed when the remote side asked for it. Returns whether bytes were
 * queued. */
bool rokan_term_paste(RokanTerm *t, const uint8_t *ptr, size_t len);

/* Sends text the app types for the user, as rokan_term_paste does, but not counted by
 * rokan_term_typed. Returns whether bytes were queued. */
bool rokan_term_insert(RokanTerm *t, const uint8_t *ptr, size_t len);

/* How many inputs the user sent to this terminal: a key that starts input (not a bare modifier
 * or a release), committed text, a paste and a command bar line each add one, whether or not
 * bytes were queued; mouse, wheel, focus reports, replies and rokan_term_insert add none. 0 for a
 * NULL handle. */
uint64_t rokan_term_typed(RokanTerm *t);

/* Reports a focus change when the remote side asked for focus reports. */
void rokan_term_focus(RokanTerm *t, bool focused);

/* Handles a mouse event; returns whether a mouse report was queued. */
bool rokan_term_mouse(RokanTerm *t, const RokanMouseEvent *event);

/* Handles a wheel step at a cell: reported to the remote side, sent as arrow keys on the alternate
 * screen, or scrolls the viewport. Positive `lines` is up. `mods` is ROKAN_MOD_* bits. */
void rokan_term_wheel(RokanTerm *t, int32_t lines, uint16_t col, uint16_t row, uint32_t mods);

/* Starts a selection of ROKAN_SELECT_* `kind` at a cell; `side` is ROKAN_SIDE_*. */
void rokan_term_select_start(RokanTerm *t, uint8_t kind, uint16_t col, uint16_t row, uint8_t side);

/* Extends the current selection to a cell; `side` is ROKAN_SIDE_*. */
void rokan_term_select_update(RokanTerm *t, uint16_t col, uint16_t row, uint8_t side);

void rokan_term_select_clear(RokanTerm *t);

/* Starts a regex search and marks its visible matches; returns false for an invalid pattern. An
 * empty pattern clears the search and returns true. */
bool rokan_term_search(RokanTerm *t, const uint8_t *ptr, size_t len);

/* Focuses the next match and scrolls to it; returns whether one was found. `forward = true`
 * searches towards older output (the first call starts at the bottom of the viewport and goes up);
 * `false` searches towards newer output (starting at the top and going down). Both wrap around. */
bool rokan_term_search_next(RokanTerm *t, bool forward);

typedef struct {
    size_t index;
    size_t total;
} RokanSearchPosition;

RokanSearchPosition rokan_term_search_position(RokanTerm *t);

void rokan_term_search_clear(RokanTerm *t);

/* Returns the selected text, or ptr == NULL without a selection. */
RokanString rokan_term_selection_text(RokanTerm *t);

/* Returns the link at a cell (its OSC 8 URI, else a detected URL), or ptr == NULL. Opening it is
 * up to the caller. `generation` is the `generation` of the frame the view drew and the cell is
 * looked up in: the call answers only while that frame is still the latest and no newer output is
 * waiting to be published, and returns ptr == NULL otherwise (acquire the next frame and retry). A
 * detected URL that may extend past the scanned lines is not returned either. */
RokanString rokan_term_link_at(RokanTerm *t, uint64_t generation, uint16_t col, uint16_t row);

/* Frees a string returned by this interface; ptr == NULL is a no-op. */
void rokan_string_free(RokanString string);

#ifdef __cplusplus
}
#endif

#endif
