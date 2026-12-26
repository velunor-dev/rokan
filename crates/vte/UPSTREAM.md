# Upstream: vte

- Crate: `vte` 0.15.0, as published on crates.io.
- Repository: https://github.com/alacritty/vte, commit `3b3da71c34cc1256c7e20981cf03f8eb95e08ffc`, repository root (from the package's `.cargo_vcs_info.json`).
- License: Apache-2.0 OR MIT. `LICENSE-APACHE` and `LICENSE-MIT` are copied unchanged. The published package has no NOTICE file, so there is none to carry over.

## What was copied

| Upstream path | Rokan path |
| --- | --- |
| `src/**` | `crates/vte/src/**` |
| `tests/demo.vte` | `crates/vte/tests/demo.vte` |
| `LICENSE-APACHE`, `LICENSE-MIT` | `crates/vte/` |

Not copied: `Cargo.toml` and `Cargo.toml.orig` (the manifest is rewritten, see below), `Cargo.lock`, `CHANGELOG.md`, `README.md`, `examples/`, `doc/`, `rustfmt.toml`, `.builds/`, `.gitignore`.

## Comparing with a new upstream version

The vendored sources are formatted with this repository's `rustfmt.toml`, not upstream's. Format the new upstream sources the same way before diffing, otherwise every reflowed line shows up:

```sh
cd <extracted vte-X.Y.Z>
rustfmt --edition 2021 --config-path <rokan>/rustfmt.toml src/lib.rs
diff -ru src <rokan>/crates/vte/src
```

The files in the table above were imported verbatim from the published package. The list below covers workspace formatting, the rewritten manifest and local source changes.

## Modifications

1. Formatting: `src/lib.rs` and `src/ansi.rs` were reformatted by `cargo fmt` with the workspace `rustfmt.toml` (`max_width = 160`). `src/params.rs` is unchanged.
2. Both reformatted files start with `// Modified by the Rokan project; see UPSTREAM.md.` (Apache-2.0 section 4(b)).
3. `src/lib.rs`: lint allow on `pub mod ansi`, see below. Upstream's crate-level `#![deny(clippy::all, clippy::if_not_else, clippy::enum_glob_use)]` is kept.
4. Manifest (`Cargo.toml`):
   - Package `rokan-vte`, library name still `vte`, so upstream's `use vte::...` paths are unchanged. `version = "0.15.0"`, edition 2021 and `license = "Apache-2.0 OR MIT"` as upstream.
   - Features as upstream (`default = ["std"]`, `std`, `ansi`, `serde`). The `parselog` example is not declared because `examples/` is not copied.
   - Dependencies come from the root `[workspace.dependencies]` with upstream's version requirements; `bitflags`, `log` and `serde` share an entry with `rokan-term` that uses the stricter requirement of the two (see `crates/term/UPSTREAM.md`).
   - `[lints.cargo] unused_dependencies = "allow"`: `arrayvec` is only used without the `std` feature, and every Rokan build that links `rokan-term` enables `std`, so cargo 1.100.0 reports it as unused there. `rokan-agent` alone builds without `std` (see 8), which is where `arrayvec` is used. The dependency stays as upstream declares it.
5. `src/lib.rs`, OSC size cap with the `std` feature: new constant `MAX_OSC_STD_RAW` (2 MiB) and field `Parser::osc_discard`. Upstream's `std` buffer is a `Vec` that grows without limit while an OSC command is unterminated, across `advance` calls, so remote output can exhaust memory. `action_osc_put` now replaces the buffer with an empty `Vec` (releasing it) and sets `osc_discard` when one more byte would exceed the cap; while it is set, bytes are dropped and `osc_end` dispatches nothing, then clears it. The terminator (BEL, ST, CAN, SUB) is handled by the unchanged state machine, so parsing resumes after it. The crate doc lists the difference. Covered by `tests::oversized_osc_is_discarded` and `tests::large_osc_52_within_cap_dispatches` (a 1 MiB OSC 52 still dispatches).
6. `src/ansi.rs`, notifications and command boundaries for Rokan's session state: `Handler` gains `notify(title, body)`, `command_start()` and `command_end(exit)`, default no-ops like the others. `osc_dispatch` gains arms for OSC 9, 133 and 777; their text is the parameters joined with `;`, cut to the first 1024 bytes and converted with `String::from_utf8_lossy` (nested helper `text`). `text` copies only bytes within that cap and stops at the first parameter that starts once the cap is reached, so no separator is written past it. OSC 9 with a second parameter calls `notify(None, text)` unless that parameter is a decimal number from 1 to 12 (ConEmu's subcommands such as `9;4` progress and `9;9` working directory) or the text is empty. OSC 777 whose second parameter is `notify` and that has a third calls `notify(Some(third), rest)`, the rest possibly empty. OSC 133 with a second parameter of exactly `C` calls `command_start()`; exactly `D` calls `command_end` with the third parameter parsed as `i32`, or `None` when it is missing or does not parse. Everything else stays unhandled as before. The state machine in `src/lib.rs` is unchanged, so the 16-parameter cap still drops everything from the 16th `;` on. Covered by `rokan-term`'s `session::tests::session_osc9_and_777_are_notify_events`, `session_notify_text_survives_semicolons_bad_utf8_and_split_feeds`, `session_notify_payload_is_capped`, `session_conemu_osc9_and_other_777_are_not_notifications` and `session_osc133_reports_command_start_and_end`.
7. `src/ansi.rs`, working directory and prompt marks for Rokan's shell integration: `Handler` gains `working_directory(url)` and `prompt_start()`, default no-ops. `osc_dispatch` gains an arm for OSC 7: with exactly one parameter after the `7` that is non-empty, at most 4096 bytes and valid UTF-8 (`str::from_utf8`), it calls `working_directory` with that parameter unchanged; otherwise it returns without calling `unhandled` (which would format the whole payload). A raw `;` in the payload makes more than one parameter, so such a payload is dropped. OSC 133 with a second parameter of exactly `A` calls `prompt_start()`, whatever follows; other OSC 133 letters except `C` and `D` stay unhandled. Covered by `rokan-term`'s `session::tests::session_osc7_reports_the_working_directory` and `prompt_start_emits_nothing_and_marks_the_cursor_cell`.
8. `src/lib.rs`, ground state for `rokan-agent`'s session tracker: new public method `Parser::is_ground`, true when the parser is in the ground state with no partial UTF-8 character pending, so the tracker places its replay checkpoints between sequences and characters. The state machine is unchanged. `rokan-agent` depends on this crate with `default-features = false` and without `std`, so its OSC buffer is the fixed `MAX_OSC_RAW` (1024 bytes) array and does not grow with its input; a build that also links `rokan-term` (the agent's tests, workspace builds) gets `std` by feature unification. Covered by `tests::is_ground_only_between_sequences_and_characters`, which runs with and without `std` (`cargo test -p rokan-vte --no-default-features`).

## Lint allows

| Module | Allow | Where it fires |
| --- | --- | --- |
| `ansi` | `clippy::useless_borrows_in_formatting`, `clippy::manual_is_multiple_of` | `src/ansi.rs` (1 each) |
| crate (manifest) | cargo `unused_dependencies` | `arrayvec`, see above |

## License checking

`rokan-vte` is a private workspace package (`publish = false`). `deny.toml` sets `private = { ignore = true }`, so cargo-deny does not check its own license field; its license is as stated in the manifest and the bundled `LICENSE-*` files. The third-party crates it pulls in are checked as usual.
