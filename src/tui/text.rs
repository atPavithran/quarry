//! Fits text into columns.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Cuts text to `width` columns, ending in `…` if something was cut.
pub fn fit(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    let mut cut = String::new();
    let mut used = 1;
    for c in text.chars() {
        used += c.width().unwrap_or(0);
        if used > width {
            break;
        }
        cut.push(c);
    }
    if width > 0 {
        cut.push('…');
    }
    cut
}

/// Breaks text into lines of at most `width` columns, at spaces if possible.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.width() + 1 + word.width() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&fit(word, width));
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Wraps a whole document, keeping its line breaks, blank lines and indents.
pub fn wrap_document(text: &str, width: usize) -> Vec<String> {
    text.lines()
        .flat_map(|line| {
            let indent = &line[..line.len() - line.trim_start().len()];
            let lines = wrap(line, width.saturating_sub(indent.len()));
            if lines.is_empty() {
                return vec![String::new()];
            }
            lines.into_iter().map(|part| format!("{indent}{part}")).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_by_columns_not_letters() {
        assert_eq!(fit("短い文章です", 7), "短い文…");
        assert_eq!(fit("short", 5), "short");
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
    }

    #[test]
    fn documents_keep_their_shape() {
        assert_eq!(wrap_document("a b c\n\n  d e", 3), ["a b", "c", "", "  d", "  e"]);
    }
}
