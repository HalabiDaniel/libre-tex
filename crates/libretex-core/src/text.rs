//! Small helpers for moving between char indices (what the editor widget
//! uses), byte indices (what Rust strings use) and line/column positions
//! (what TeX diagnostics use).

/// Byte offset of the `char_idx`-th character, clamped to the string length.
pub fn byte_of_char(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map_or(text.len(), |(b, _)| b)
}

/// Char index of a byte offset (which must lie on a char boundary).
pub fn char_of_byte(text: &str, byte_idx: usize) -> usize {
    text[..byte_idx.min(text.len())].chars().count()
}

/// Zero-based (line, column-in-chars) of a char index.
pub fn line_col_of_char(text: &str, char_idx: usize) -> (usize, usize) {
    let mut line = 0;
    let mut col = 0;
    for c in text.chars().take(char_idx) {
        if c == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Char index at the start of zero-based `line` (clamped to the end of text).
pub fn char_of_line(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    let mut seen = 0;
    for (i, c) in text.chars().enumerate() {
        if c == '\n' {
            seen += 1;
            if seen == line {
                return i + 1;
            }
        }
    }
    text.chars().count()
}

/// Byte range of the line containing `byte_idx`, without its trailing newline.
pub fn line_bounds(text: &str, byte_idx: usize) -> (usize, usize) {
    let byte_idx = byte_idx.min(text.len());
    let start = text[..byte_idx].rfind('\n').map_or(0, |i| i + 1);
    let end = text[byte_idx..]
        .find('\n')
        .map_or(text.len(), |i| byte_idx + i);
    (start, end)
}

/// Leading whitespace of the line that contains `byte_idx`.
pub fn indent_of_line_at(text: &str, byte_idx: usize) -> &str {
    let (start, end) = line_bounds(text, byte_idx);
    let line = &text[start..end];
    let trimmed = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - trimmed.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_round_trip() {
        let t = "ab\nçd\n\nef";
        assert_eq!(byte_of_char(t, 4), 5); // 'ç' is two bytes, starts at 3
        assert_eq!(char_of_byte(t, 5), 4);
        assert_eq!(line_col_of_char(t, 4), (1, 1));
        assert_eq!(char_of_line(t, 1), 3);
        assert_eq!(char_of_line(t, 3), 7);
        assert_eq!(char_of_line(t, 99), t.chars().count());
    }

    #[test]
    fn line_helpers() {
        let t = "x\n    \\item a\ny";
        let pos = t.find("item").unwrap();
        assert_eq!(
            &t[line_bounds(t, pos).0..line_bounds(t, pos).1],
            "    \\item a"
        );
        assert_eq!(indent_of_line_at(t, pos), "    ");
    }
}
