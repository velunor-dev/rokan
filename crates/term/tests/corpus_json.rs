//! Keep the shared native-view fixture JSON byte-identical to corpus::fixtures().
//! ROKAN_UPDATE_FIXTURES=1 rewrites it. Encode input as lowercase hex and preserve pretty
//! formatting with a final LF.

use std::fs;
use std::path::Path;

use rokan_term::corpus::{ExpectCell, Fixture, fixtures};
use serde::Serialize;

#[derive(Serialize)]
struct Case {
    name: &'static str,
    cols: u16,
    rows: u16,
    input: String,
    selection: Option<[[u16; 2]; 2]>,
    cells: Vec<Cell>,
    cursor: [u16; 3],
}

#[derive(Serialize)]
struct Cell {
    col: u16,
    row: u16,
    ch: u32,
    zerowidth: &'static str,
    fg: u32,
    bg: u32,
    flags: u32,
}

fn case(fixture: &Fixture) -> Case {
    let (col, row, shape) = fixture.expect_cursor;
    Case {
        name: fixture.name,
        cols: fixture.cols,
        rows: fixture.rows,
        input: fixture.input.iter().map(|byte| format!("{byte:02x}")).collect(),
        selection: fixture.selection.map(|((a, b), (c, d))| [[a, b], [c, d]]),
        cells: fixture.expect_cells.iter().map(cell).collect(),
        cursor: [col, row, u16::from(shape)],
    }
}

fn cell(expect: &ExpectCell) -> Cell {
    Cell {
        col: expect.col,
        row: expect.row,
        ch: u32::from(expect.ch),
        zerowidth: expect.zerowidth,
        fg: expect.fg,
        bg: expect.bg,
        flags: expect.flags,
    }
}

#[test]
fn fixtures_json_is_current() {
    let cases: Vec<Case> = fixtures().iter().map(case).collect();
    let mut json = serde_json::to_string_pretty(&cases).expect("fixtures serialize");
    json.push('\n');
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ref/fixtures.json");
    if std::env::var_os("ROKAN_UPDATE_FIXTURES").is_some_and(|value| value == "1") {
        fs::write(&path, json).expect("write fixtures.json");
        return;
    }
    let current = fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    assert!(current == json.as_bytes(), "{} is stale; rerun with ROKAN_UPDATE_FIXTURES=1", path.display());
}
