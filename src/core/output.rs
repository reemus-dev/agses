//! Text tables that fit the terminal, display widths, and JSON printing.

use std::env;
use std::io::{self, IsTerminal as _, Write};

use serde::Serialize;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::json;

const DEFAULT_WIDTH: usize = 120;
const GAP: &str = "  ";

/// The terminal's width, else `COLUMNS`, else 120
pub fn output_width() -> usize {
    if io::stdout().is_terminal()
        && let Some((terminal_size::Width(width), _)) = terminal_size::terminal_size()
        && width > 0
    {
        return usize::from(width);
    }
    env::var("COLUMNS")
        .ok()
        .and_then(|columns| columns.trim().parse().ok())
        .filter(|&columns| columns > 0)
        .unwrap_or(DEFAULT_WIDTH)
}

/// The columns a terminal gives `text`
pub fn width(text: &str) -> usize {
    text.width()
}

/// `text` cut to `width` columns, with `…` in place of what was cut, and
/// padded with spaces to `width` when `pad` is set
pub fn truncate(text: &str, width: usize, pad: bool) -> String {
    let mut result = if self::width(text) > width {
        let mut cut = String::new();
        let mut used = 0;
        for char in text.chars() {
            let char_width = char.width().unwrap_or(0);
            if used + char_width + 1 > width {
                break;
            }
            cut.push(char);
            used += char_width;
        }
        if width > 0 {
            cut.push('…');
        }
        cut
    } else {
        text.to_owned()
    };
    if pad {
        let padding = width.saturating_sub(self::width(&result));
        result.extend(std::iter::repeat_n(' ', padding));
    }
    result
}

/// A column-aligned table that fits `maximum_width`. Flexible columns shrink
/// first, in the order given, each down to its header's width. Then the widest
/// column shrinks.
pub fn table(
    headers: &[&str],
    rows: &[Vec<String>],
    flexible: &[usize],
    maximum_width: usize,
) -> String {
    let maximum_width = maximum_width.max(1);
    let header_widths: Vec<usize> = headers.iter().map(|header| width(header)).collect();
    let mut widths: Vec<usize> = header_widths
        .iter()
        .enumerate()
        .map(|(column, &header)| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| width(cell))
                .fold(header, usize::max)
        })
        .collect();
    let mut table_width =
        GAP.len() * headers.len().saturating_sub(1) + widths.iter().sum::<usize>();

    while table_width > maximum_width {
        let flexible = flexible
            .iter()
            .copied()
            .find(|&column| widths.get(column) > header_widths.get(column));
        // The first of the widest columns
        let widest = widths
            .iter()
            .enumerate()
            .filter(|&(_, &width)| width > 1)
            .fold(
                None,
                |widest: Option<(usize, usize)>, (column, &width)| match widest {
                    Some((_, most)) if width <= most => widest,
                    _ => Some((column, width)),
                },
            )
            .map(|(column, _)| column);
        let Some(width) = flexible
            .or(widest)
            .and_then(|column| widths.get_mut(column))
        else {
            break;
        };
        *width -= 1;
        table_width -= 1;
    }

    let line = |cells: &[&str]| -> String {
        let cells: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, &width)| truncate(cell, width, true))
            .collect();
        cells.join(GAP).trim_end().to_owned()
    };
    let mut lines = vec![
        line(headers),
        widths
            .iter()
            .map(|&width| "-".repeat(width))
            .collect::<Vec<_>>()
            .join(GAP),
    ];
    for row in rows {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        lines.push(line(&cells));
    }
    lines.join("\n")
}

/// `value` as indented JSON on its own line
pub fn print_json(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    writeln!(out, "{}", json::to_pretty(value))
}
