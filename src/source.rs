/// text のバイト位置の範囲。end は含まない。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Span {
        Span {
            start: start as u32,
            end: end as u32,
        }
    }

    /// 両方を覆う範囲。
    pub fn to(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

pub struct SourceFile {
    pub name: String,
    pub text: String,
    line_starts: Vec<usize>,
}

impl SourceFile {
    /// 先頭の BOM を除き、CRLF と CR を LF にそろえる。
    pub fn new(name: &str, text: &str) -> SourceFile {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        SourceFile {
            name: name.to_string(),
            text,
            line_starts,
        }
    }

    /// 1 始まりの (行, 列)。列は文字数で数える。
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let line = self.line_starts.partition_point(|&s| s <= offset);
        let start = self.line_starts[line - 1];
        let col = self.text[start..offset].chars().count() + 1;
        (line, col)
    }

    /// 改行を含まない。
    pub fn line_text(&self, line: usize) -> &str {
        let start = self.line_starts[line - 1];
        let end = self
            .line_starts
            .get(line)
            .map_or(self.text.len(), |&e| e - 1);
        &self.text[start..end]
    }

    pub fn slice(&self, span: Span) -> &str {
        &self.text[span.start as usize..span.end as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_newlines() {
        let s = SourceFile::new("a.pto", "\u{feff}a\r\nb\rc");
        assert_eq!(s.text, "a\nb\nc");
    }
    #[test]
    fn line_col_counts_chars() {
        let s = SourceFile::new("a.pto", "x = 1\ns = \"あい\" + y\n");
        let off = s.text.find('y').unwrap();
        assert_eq!(s.line_col(off), (2, 12));
        assert_eq!(s.line_text(2), "s = \"あい\" + y");
    }
    #[test]
    fn last_line_without_newline() {
        let s = SourceFile::new("a.pto", "a\nbc");
        assert_eq!(s.line_col(3), (2, 2));
        assert_eq!(s.line_text(2), "bc");
    }
}
