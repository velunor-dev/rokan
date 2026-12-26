# Upstream: alacritty_terminal

- Crate: `alacritty_terminal` 0.26.0, as published on crates.io.
- Repository: https://github.com/alacritty/alacritty, commit `94e7c8874e526b1e67b349d9ba30ddf81669119e`, path `alacritty_terminal/` (from the package's `.cargo_vcs_info.json`).
- License: Apache-2.0. `LICENSE-APACHE` is copied unchanged. The published package has no NOTICE file, so there is none to carry over.

## What was copied

| Upstream path | Rokan path |
| --- | --- |
| `src/**` | `crates/term/src/**` |
| `tests/ref.rs` | `crates/term/tests/ref.rs` |
| `tests/ref/` (all 45 reference cases) | `crates/term/tests/ref/` |
| `LICENSE-APACHE` | `crates/term/LICENSE-APACHE` |

Not copied: `Cargo.toml` and `Cargo.toml.orig` (the manifest is rewritten, see below), `Cargo.lock`, `CHANGELOG.md`, `README.md`.

Added by Rokan: `tests/ref/.gitattributes` (`*.recording -text`). The recordings contain CRLF bytes; without it, a global `core.autocrlf` setting rewrites them on commit and the reference tests compare against different input.

## Comparing with a new upstream version

The vendored sources are formatted with this repository's `rustfmt.toml`. Format the new upstream sources the same way before diffing, otherwise every reflowed line shows up:

```sh
cd <extracted alacritty_terminal-X.Y.Z>
rustfmt --edition 2024 --config-path <rokan>/rustfmt.toml src/lib.rs tests/ref.rs
diff -ru src <rokan>/crates/term/src; diff -ru tests <rokan>/crates/term/tests
```

The files in the table above were imported verbatim from the published package. The list below covers workspace formatting, the rewritten manifest and local source changes.

## Modifications

1. Formatting: every `.rs` file except `src/event.rs`, `src/term/color.rs` and `src/thread.rs` was reformatted by `cargo fmt` with the workspace `rustfmt.toml` (`max_width = 160`).
2. Every source file that differs from upstream (all reformatted files plus `src/lib.rs` and `src/event.rs`) starts with `// Modified by the Rokan project; see UPSTREAM.md.` (Apache-2.0 section 4(b)).
3. `src/lib.rs`: upstream's crate root is merged into Rokan's. The crate doc comment is Rokan's. Removed `#![deny(clippy::all, clippy::if_not_else, clippy::enum_glob_use)]` and `#![cfg_attr(clippy, deny(warnings))]`; the workspace gate (`clippy -D warnings`) applies instead. Kept `#![warn(rust_2018_idioms, future_incompatible)]`. The unused `src/event_loop.rs` is removed. ConPTY retains its 1 MiB pipe capacity (16 of the 64 KiB reads defined in `tty`). The `tty` and `pty` module declarations carry `#[cfg(feature = "local-pty")]`. Lint allows are listed below.
4. `tests/ref.rs` and the `mock_term` doc test in `src/term/mod.rs`: `alacritty_terminal::` renamed to `rokan_term::`.
5. Manifest (`Cargo.toml`):
   - Package `rokan-term`, library `rokan_term`. `version = "0.26.0"` is kept because `src/term/mod.rs` reports `CARGO_PKG_VERSION` in the secondary device attributes reply (`CSI > 0 ; <version> ; 1 c`) and a unit test checks it.
   - `license = "GPL-3.0-only AND Apache-2.0"`: Rokan's own code is GPL-3.0-only, the vendored code stays Apache-2.0.
   - Edition 2024, the same as upstream's workspace.
   - Cargo's default target auto-discovery replaces upstream's `autotests = false` and `[[test]] name = "ref"`, so new `tests/*.rs` files are picked up.
   - `vte = { package = "rokan-vte", path = "../vte", default-features = false, features = ["std", "ansi"] }` replaces the crates.io `vte` 0.15.0 (see `crates/vte/UPSTREAM.md`).
   - Default features are `serde` (as upstream) and `local-pty` (new). `local-pty` gates the `tty` and `pty` modules and the dependencies only they use: `home`, `polling`, and per target `libc`, `rustix`, `rustix-openpty`, `signal-hook` (unix) and `miow`, `piper`, `windows-sys` (windows). `cargo build -p rokan-term --no-default-features --features serde` builds without them.
   - Third-party dependencies are declared in the root `[workspace.dependencies]` with upstream's version requirements. Where `rokan-vte` and `rokan-term` share a dependency, the workspace entry uses the stricter of the two requirements: `bitflags` `2.4.1` (upstream vte asks `2.3.3`, with `default-features = false`, which is a no-op for bitflags 2), `log` `0.4.17` (upstream here asks `0.4`), `serde` `1.0.160` with `derive` (upstream here asks `1`; `rc` is added in this manifest).
   - Upstream declares `serde_json` as a dev-dependency with version requirement `1.0.0`. Rokan inherits the workspace requirement `1.0.154` through `serde_json.workspace = true`.

6. `src/term/mod.rs`, `Term::push_keyboard_mode`: when the keyboard mode stack is full, upstream removes the oldest entry of `title_stack` instead of `keyboard_mode_stack`, which panics when the title stack is empty (more than 4096 `CSI > Ps u` pushes). It now removes from `keyboard_mode_stack`. Covered by `session::tests::session_kitty_stack_overflow_does_not_panic`.
7. `src/grid/mod.rs`, `Grid`: new field `scrolled_lines: u64` (`#[serde(default)]`, so the reference test grids still load) and accessor `Grid::scrolled_lines`. `Grid::scroll_up` adds `positions` to it whenever the scrolled region starts at the top of the screen, including when the history is full and the oldest lines are dropped. It never decreases. `interact.rs` uses it to keep the focused search match on the same text while output scrolls.
8. `src/grid/mod.rs`, `Grid::scroll_display`: `Scroll::Delta` adds the count to the display offset in `i64` and then clamps to `0..=history_size`. Upstream adds in `i32`, which overflows for counts near `i32::MAX` when the offset is not zero (a panic in debug builds). Covered by `interact::tests::scroll_display_extremes_saturate`.
9. `src/tty/unix.rs`, `ToWinsize for WindowSize`: the pixel sizes are computed in `u32` and saturated to `u16`. Upstream multiplies in `c_ushort`, which overflows for large windows (a panic in debug builds).
10. `src/tty/unix.rs`, new `Pty::resize(&self, WindowSize) -> io::Result<()>`: the `TIOCSWINSZ` ioctl, returning the error. `OnResize::on_resize` calls it and keeps upstream's behaviour of exiting the process on failure; `src/pty.rs` calls `Pty::resize` and only logs the error. Covered by `pty::tests::pty_resize_reaches_child`.
11. `src/tty/unix.rs`, `Drop for Pty`: signals the child only while it is not yet reaped (`try_wait` returns `None`); upstream sends `SIGHUP` even after the child was reaped, when its pid may already belong to another process. After `SIGHUP` it polls `try_wait` every 10 ms (new helper `Pty::exited_by`) for at most `HANGUP_TIMEOUT` (1 s, a new constant), then sends `SIGKILL` (`Child::kill`) and polls for at most `KILL_TIMEOUT` (0.5 s, new). A child still not reaped then is handed to a detached `rokan-pty-reaper` thread that `waitpid`s it (retrying `EINTR`); a failure to start that thread is logged. Upstream's final blocking `wait` is gone, so a drop never blocks for more than about 1.5 s; upstream waited without a limit, so a child that ignores `SIGHUP` blocked the drop forever. Covered by `pty::tests::pty_shutdown_kills_child` and `pty::tests::pty_shutdown_kills_child_ignoring_hangup`; the reaper path needs a child that survives `SIGKILL` (uninterruptible sleep) and has no test.
12. `src/grid/mod.rs`, `Grid::scroll_up`: the display offset grows with the scrolled lines only when the scrolled region starts at the top, the only case where lines move into history. Upstream also grows it for a scroll region below the top, which adds no history, so a viewport scrolled back while a region scrolls ends with a display offset larger than the history and indexes past the stored lines (a panic in debug builds). Covered by `grid::tests::scroll_up_in_region_keeps_display_offset` and `tests/stress.rs` `many_sessions_with_scrollback`.
13. `src/tty/unix.rs`, `EventedReadWrite::deregister`: deletes the signal pipe even when deleting the PTY file fails, and returns the file's error after that. Upstream stops at the first error, which leaves the signal pipe registered when `src/pty.rs` has already removed a hung-up PTY file from the poller.
14. `src/grid/mod.rs`, `Grid`: new field `resets: u64` (`#[serde(default)]`) and accessor `Grid::resets`. `Grid::reset` (called by `Term::reset_state`, i.e. RIS) increments it. `interact.rs` records it with the focused search match and drops the focus when it changed, so text that reappears at the same place after a reset is not taken for the old match. Covered by `interact::tests::focus_dropped_on_reset_even_if_text_returns`.
15. `src/term/search.rs`, new `RegexSearch::right_dfas`: returns the forward and reverse lazy DFAs (with their caches) that `Term::regex_search_right` uses, or `None` when the pattern can match empty or uses a look-around assertion. `hint.rs` runs them over a copy of each logical line to mark visible search matches without upstream's per-cell grid walk. Covered by `hint::tests::line_matches_agree_with_upstream` and `hint::tests::lookaround_and_empty_matching_patterns_use_upstream_search`.
16. `src/event.rs` and `src/term/mod.rs`, notifications and command boundaries (see `crates/vte/UPSTREAM.md`, item 6): `Event` gains `Notify { title, body }`, `CommandStart` and `CommandEnd(Option<i32>)`, and the hand-written `Debug for Event` formats them. `impl Handler for Term` implements `notify`, `command_start` and `command_end` by sending those events, the way `bell` sends `Event::Bell`. `src/session.rs` (Rokan's own) turns them into `TermEvent`s.
17. Working directory and prompt marks (see `crates/vte/UPSTREAM.md`, item 7): `src/event.rs`: `Event` gains `WorkingDirectory(String)`, formatted by the hand-written `Debug for Event`; `impl Handler for Term` in `src/term/mod.rs` sends it from `working_directory`. `src/term/cell.rs`: `Flags` gains `PROMPT` (bit 15, unused upstream), an internal mark that a prompt starts at the cell. `src/term/mod.rs`: `Term::prompt_start` sets it on the cursor cell unless the alternate screen is active, and sends no event; `Term::write_at_cursor` keeps a cell's `PROMPT` when it writes the cell (the new flags are the template's plus that bit). Everything else treats the bit as upstream treats any flag: erasing and resetting a cell clear it, reflow, scrolling and line insertion or deletion move it with the cell, and clearing or evicting history drops it. `src/frame.rs` (Rokan's own) does not map it into frames; `src/interact.rs` reads it for `Terminal::jump_prompt`. Covered by `session::tests::prompt_start_emits_nothing_and_marks_the_cursor_cell`, `prompt_marks_stay_off_the_alternate_screen` and the `interact::tests` `jump_prompt_*`, `prompt_marks_survive_a_reflow`, `clearing_the_screen_keeps_marks_and_clearing_the_history_drops_them`, `erasing_a_line_and_a_reset_drop_marks`, `evicted_history_takes_its_marks` and `marks_on_the_primary_screen_survive_the_alternate_screen`.
18. `src/term/cell.rs`, `Cell::push_zerowidth`: a cell keeps at most `ZEROWIDTH_LIMIT` (16, a new constant) zerowidth characters and drops later ones. Upstream pushes without a limit, so a remote that writes combining characters over one cell grows its memory and every frame that packs it without bound. Covered by `term::tests::zerowidth_characters_per_cell_are_capped`.
19. `src/tty/cmdline.rs` quotes Windows program names containing spaces or tabs separately from argument escaping. It includes the upstream escape cases so they also run on Unix. Local sessions enable escaped arguments.
20. `src/tty/windows/{mod,conpty}.rs` return errors from pseudoconsole creation and resize. The Windows pipe adapters in `blocking.rs` report pending I/O as WouldBlock and rearm the reader after a successful read. Hangup cancels only pipe notifications.
21. `src/tty/windows/{conpty,child,mod,blocking}.rs` create the shell suspended, assign it to a kill-on-close job and resume it. The poller watches the owned process handle once, independently of pipe registration. Dropping the buffered reader lets the worker drain even a full pipe. ConPTY terminates the job before closing the pseudoconsole, while the worker still holds the OS reader.

## Code adapted from the Alacritty application

`src/hint.rs` (Rokan's own file) adapts code from `alacritty` 0.17.0, the same git commit `94e7c8874e526b1e67b349d9ba30ddf81669119e` (Apache-2.0): `URL_REGEX` from `alacritty/src/config/ui_config.rs`, and `visible_regex_match_iter` plus `HintPostProcessor` from `alacritty/src/display/hint.rs`. Its file header names the paths and the commit.

`src/input/` (Rokan's own module) adapts input encoding from the same `alacritty` 0.17.0 commit (Apache-2.0); each file header names its upstream paths and lists the changes:

- `src/input/keyboard.rs`: `key_input`, `key_release`, `alt_send_esc`, `is_modifier_key`, `should_build_sequence`, `build_sequence`, `SequenceBuilder` and `is_control_character` from `alacritty/src/input/keyboard.rs`; the `Action::Esc` entries of `default_key_bindings` and of the macOS `platform_key_bindings` from `alacritty/src/config/bindings.rs` (Super+K is left to the view); winit 0.30's `NamedKey::to_text`.
- `src/input/mouse.rs`: `mouse_moved`, `mouse_report`, `normal_mouse_report`, `sgr_mouse_report`, `on_mouse_press`, `on_mouse_release`, `mouse_input` and `scroll_terminal` from `alacritty/src/input/mod.rs`.
- `src/input/mod.rs`: `ActionContext::paste`, `on_terminal_input_start` and the `Ime::Commit` handler from `alacritty/src/event.rs`, and `on_focus_change` from `alacritty/src/input/mod.rs`. A bracketed paste is sent as one message.

## Lint allows

Rust 1.100.0 clippy flags upstream code that `-D warnings` turns into errors. Each allow sits on the module declaration in `src/lib.rs`:

| Module | Allow | Where it fires |
| --- | --- | --- |
| `selection` | `clippy::collapsible_if` | `src/selection.rs` (1) |
| `term` | `clippy::collapsible_if`, `clippy::manual_is_multiple_of` | `src/term/mod.rs` (1 each) |
| `tty` | `clippy::question_mark` | `src/tty/unix.rs` (3) |

Cross-check `src/tty/windows/` on macOS with `cargo clippy --target x86_64-pc-windows-gnu -p rokan-term -- -D warnings`.

## License checking

`rokan-term` and `rokan-vte` are private workspace packages (`publish = false`). `deny.toml` sets `private = { ignore = true }`, so cargo-deny does not check their own license fields; their licenses are as stated in their manifests and the bundled `LICENSE-*` files. The third-party crates they pull in are checked as usual, and `cargo-deny --all-features` also covers the dependency set used with `local-pty` turned off.
