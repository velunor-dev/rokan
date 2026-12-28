//! Where a typed line, counting from 1, or percentage leads. Of a large file the lines are not known, so there a
//! percentage is one of its bytes.

use crate::app::{AppError, app_error};
use crate::i18n::Text;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Target {
    Line(u64),
    Percent(f64),
}

impl Target {
    pub(super) fn parse(text: &str) -> Result<Self, Text> {
        let text = text.trim();
        let target = match text.strip_suffix(['%', '％']) {
            Some(percent) => percent.trim().parse().ok().filter(|percent| (0.0..=100.0).contains(percent)).map(Self::Percent),
            None => text.parse().ok().filter(|line| *line > 0).map(Self::Line),
        };
        target.ok_or_else(|| Text::new("document-goto-invalid"))
    }
}

/// The row, from 0, of a document with `rows`. A line past the end leads to the last one.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn document_row(target: String, rows: u32) -> Result<u32, AppError> {
    let last = rows - 1;
    Ok(match Target::parse(&target).map_err(|text| app_error(&text))? {
        Target::Line(line) => (line - 1).min(last.into()) as u32,
        Target::Percent(percent) => (last as f64 * percent / 100.0).round() as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_or_a_percentage_leads_to_a_row() {
        for (target, rows, row) in [
            ("1", 11, 0),
            (" 8 ", 11, 7),
            ("999", 11, 10),
            ("0%", 11, 0),
            ("50%", 11, 5),
            ("50 %", 11, 5),
            ("50％", 4, 2),
            ("33%", 4, 1),
            ("99%", 11, 10),
            ("94%", 11, 9),
            ("100%", 11, 10),
            ("100%", 1, 0),
        ] {
            assert_eq!(document_row(target.into(), rows), Ok(row), "{target} of {rows}");
        }
    }
}
