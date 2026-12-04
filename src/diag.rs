use crate::msg;
use crate::source::{SourceFile, Span};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub span: Span,
    pub message: String,
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub labels: Vec<Label>,
    pub help: Option<String>,
}

impl Diagnostic {
    fn new(severity: Severity, message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic {
            severity,
            message: message.into(),
            labels: vec![Label {
                span,
                message: String::new(),
                primary: true,
            }],
            help: None,
        }
    }

    /// 文言なしの主ラベルを1つ持つ。
    pub fn error(message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic::new(Severity::Error, message, span)
    }

    pub fn warning(message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic::new(Severity::Warning, message, span)
    }

    pub fn primary_label(mut self, message: impl Into<String>) -> Diagnostic {
        if let Some(l) = self.labels.iter_mut().find(|l| l.primary) {
            l.message = message.into();
        }
        self
    }

    /// 副ラベルを足す。
    pub fn label(mut self, span: Span, message: impl Into<String>) -> Diagnostic {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: false,
        });
        self
    }

    /// 副ラベルを足す。同じ位置のラベルがすでにあれば足さない。
    pub fn push_label(&mut self, span: Span, message: impl Into<String>) {
        if self.labels.iter().any(|l| l.span == span) {
            return;
        }
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: false,
        });
    }

    pub fn help(mut self, message: impl Into<String>) -> Diagnostic {
        self.help = Some(message.into());
        self
    }

    pub fn primary_span(&self) -> Span {
        self.labels
            .iter()
            .find(|l| l.primary)
            .map_or_else(Span::default, |l| l.span)
    }
}

pub fn has_errors(ds: &[Diagnostic]) -> bool {
    ds.iter().any(|d| d.severity == Severity::Error)
}

/// 主ラベルの位置順。間に空行。
pub fn render_all(ds: &[Diagnostic], src: &SourceFile) -> String {
    let mut sorted: Vec<&Diagnostic> = ds.iter().collect();
    sorted.sort_by_key(|d| d.primary_span().start);
    sorted
        .iter()
        .map(|d| render(d, src))
        .collect::<Vec<_>>()
        .join("\n")
}

struct Placed<'a> {
    line: usize,
    indent: usize,
    width: usize,
    label: &'a Label,
}

fn place<'a>(l: &'a Label, src: &SourceFile) -> Placed<'a> {
    let (line, col) = src.line_col(l.span.start as usize);
    let text = src.line_text(line);
    let before: &str = &text[..text
        .char_indices()
        .nth(col - 1)
        .map_or(text.len(), |(i, _)| i)];
    let rest = &text[before.len()..];
    let len = (l.span.end.saturating_sub(l.span.start)) as usize;
    let mut end = len.min(rest.len());
    while !rest.is_char_boundary(end) {
        end -= 1;
    }
    Placed {
        line,
        indent: before.width(),
        width: rest[..end].width().max(1),
        label: l,
    }
}

pub fn render(d: &Diagnostic, src: &SourceFile) -> String {
    let mut placed: Vec<Placed> = d.labels.iter().map(|l| place(l, src)).collect();
    placed.sort_by_key(|p| (p.line, p.indent));
    let (hline, hcol) = src.line_col(d.primary_span().start as usize);
    let kind = match d.severity {
        Severity::Error => msg::severity_error(),
        Severity::Warning => msg::severity_warning(),
    };
    let mut out = format!("{}:{}:{}: {}: {}\n", src.name, hline, hcol, kind, d.message);
    let g = placed
        .iter()
        .map(|p| p.line)
        .max()
        .unwrap_or(1)
        .to_string()
        .len();
    let pad = " ".repeat(g);
    out.push_str(&format!("{pad} |\n"));
    let mut last = 0;
    for p in &placed {
        if p.line != last {
            let text = src.line_text(p.line);
            if text.is_empty() {
                out.push_str(&format!("{:>g$} |\n", p.line));
            } else {
                out.push_str(&format!("{:>g$} | {}\n", p.line, text));
            }
            last = p.line;
        }
        let mark = if p.label.primary { '^' } else { '-' };
        let mut row = format!(
            "{pad} | {}{}",
            " ".repeat(p.indent),
            mark.to_string().repeat(p.width)
        );
        if !p.label.message.is_empty() {
            row.push(' ');
            row.push_str(&p.label.message);
        }
        out.push_str(&row);
        out.push('\n');
    }
    if let Some(h) = &d.help {
        out.push_str(&format!("{pad} = {}: {h}\n", msg::hint_word()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span_of(src: &SourceFile, needle: &str) -> Span {
        let i = src.text.find(needle).unwrap();
        Span::new(i, i + needle.len())
    }

    #[test]
    fn renders_two_lines() {
        let src = SourceFile::new("main.pto", "x = 1\ny = x + \"a\"\n");
        let d = Diagnostic::error("型が合いません：int と str", span_of(&src, "\"a\""))
            .primary_label("ここで str として使っています")
            .label(span_of(&src, "1"), "ここで int になっています");
        assert_eq!(
            render(&d, &src),
            "main.pto:2:9: エラー: 型が合いません：int と str
  |
1 | x = 1
  |     - ここで int になっています
2 | y = x + \"a\"
  |         ^^^ ここで str として使っています
"
        );
    }

    #[test]
    fn wide_chars_and_help() {
        let src = SourceFile::new("main.pto", "s = \"あい\" + 1\n");
        let d = Diagnostic::warning("テスト", span_of(&src, "1")).help("ヒントです");
        assert_eq!(
            render(&d, &src),
            "main.pto:1:12: 警告: テスト
  |
1 | s = \"あい\" + 1
  |              ^
  = ヒント: ヒントです
"
        );
    }

    #[test]
    fn wide_span_width() {
        let src = SourceFile::new("m.pto", "a = \"あい\"\n");
        let d = Diagnostic::error("x", span_of(&src, "あい"));
        assert_eq!(
            render(&d, &src),
            "m.pto:1:6: エラー: x\n  |\n1 | a = \"あい\"\n  |      ^^^^\n"
        );
    }

    #[test]
    fn same_line_labels_and_eof_span() {
        let src = SourceFile::new("m.pto", "ab cd\n");
        let d = Diagnostic::error("e", span_of(&src, "cd"))
            .primary_label("P")
            .label(span_of(&src, "ab"), "S");
        assert_eq!(
            render(&d, &src),
            "m.pto:1:4: エラー: e\n  |\n1 | ab cd\n  | -- S\n  |    ^^ P\n"
        );
        let eof = Diagnostic::error("e", Span::new(src.text.len(), src.text.len()));
        assert_eq!(
            render(&eof, &src),
            "m.pto:2:1: エラー: e\n  |\n2 |\n  | ^\n"
        );
    }

    #[test]
    fn multiline_span_stops_at_line_end() {
        let src = SourceFile::new("m.pto", "ab\ncd\n");
        let d = Diagnostic::error("e", Span::new(1, 5));
        assert_eq!(
            render(&d, &src),
            "m.pto:1:2: エラー: e\n  |\n1 | ab\n  |  ^\n"
        );
    }

    #[test]
    fn gutter_width_and_render_all() {
        let mut t = String::new();
        for i in 1..=10 {
            t.push_str(&format!("l{i}\n"));
        }
        let src = SourceFile::new("m.pto", &t);
        let a = Diagnostic::error("a", span_of(&src, "l10"));
        let b = Diagnostic::warning("b", span_of(&src, "l2"));
        let out = render_all(&[a.clone(), b.clone()], &src);
        assert_eq!(out, format!("{}\n{}", render(&b, &src), render(&a, &src)));
        assert!(render(&a, &src).contains("\n   |\n10 | l10\n   | ^^^\n"));
        assert!(has_errors(&[a, b.clone()]));
        assert!(!has_errors(&[b]));
    }
}
