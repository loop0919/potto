//! 字句解析の結果の型。

use crate::source::Span;
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Name(String),
    Int(u128),
    Float(f64),
    Str(String),
    FString(Vec<FStringPiece>),
    Kw(Keyword),
    Op(Op),
    Newline,
    Indent,
    Dedent,
    Eof,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FStringPiece {
    Lit(String),
    /// `offset` は `text` の先頭の、ファイル内のバイト位置。
    Expr {
        text: String,
        offset: u32,
        spec: Option<String>,
    },
}

macro_rules! keywords {
    ($($v:ident => $s:expr),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Keyword { $($v),* }
        impl Keyword {
            pub fn from_name(s: &str) -> Option<Keyword> {
                match s { $($s => Some(Keyword::$v),)* _ => None }
            }
            pub fn as_str(self) -> &'static str {
                match self { $(Keyword::$v => $s),* }
            }
        }
    };
}

keywords! {
    Def => "def", Return => "return", If => "if", Elif => "elif", Else => "else",
    While => "while", For => "for", In => "in", Not => "not", And => "and", Or => "or",
    Is => "is", True => "True", False => "False", None => "None", Pass => "pass",
    Break => "break", Continue => "continue", Global => "global", Nonlocal => "nonlocal",
    Import => "import", From => "from", As => "as", Assert => "assert", Del => "del",
    Lambda => "lambda", Class => "class", Try => "try", Except => "except",
    Finally => "finally", With => "with", Yield => "yield", Async => "async",
    Await => "await", Raise => "raise",
}

macro_rules! ops {
    ($($v:ident => $s:expr),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Op { $($v),* }
        impl Op {
            pub fn as_str(self) -> &'static str {
                match self { $(Op::$v => $s),* }
            }
        }
    };
}

ops! {
    Plus => "+", Minus => "-", Star => "*", Slash => "/", DoubleSlash => "//",
    Percent => "%", DoubleStar => "**", LShift => "<<", RShift => ">>", Amp => "&",
    Pipe => "|", Caret => "^", Tilde => "~",
    Lt => "<", Gt => ">", Le => "<=", Ge => ">=", EqEq => "==", NotEq => "!=", Assign => "=",
    PlusAssign => "+=", MinusAssign => "-=", StarAssign => "*=", SlashAssign => "/=",
    DoubleSlashAssign => "//=", PercentAssign => "%=", DoubleStarAssign => "**=",
    LShiftAssign => "<<=", RShiftAssign => ">>=", AmpAssign => "&=", PipeAssign => "|=",
    CaretAssign => "^=",
    LParen => "(", RParen => ")", LBracket => "[", RBracket => "]", LBrace => "{",
    RBrace => "}", Comma => ",", Colon => ":", Semicolon => ";", Dot => ".",
    Arrow => "->", FatArrow => "=>", At => "@",
}

impl fmt::Display for TokenKind {
    /// テスト用の短い表記。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenKind::Name(n) => write!(f, "${n}"),
            TokenKind::Int(v) => write!(f, "{v}"),
            TokenKind::Float(v) => write!(f, "{v:?}"),
            TokenKind::Str(s) => write!(f, "{s:?}"),
            TokenKind::FString(parts) => {
                write!(f, "fstr(")?;
                for (i, p) in parts.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    match p {
                        FStringPiece::Lit(s) => write!(f, "{s:?}")?,
                        FStringPiece::Expr {
                            text, spec: None, ..
                        } => write!(f, "{{{text}}}")?,
                        FStringPiece::Expr {
                            text,
                            spec: Some(s),
                            ..
                        } => write!(f, "{{{text}:{s}}}")?,
                    }
                }
                write!(f, ")")
            }
            TokenKind::Kw(k) => write!(f, "{}", k.as_str()),
            TokenKind::Op(o) => write!(f, "{}", o.as_str()),
            TokenKind::Newline => write!(f, "NL"),
            TokenKind::Indent => write!(f, "INDENT"),
            TokenKind::Dedent => write!(f, "DEDENT"),
            TokenKind::Eof => write!(f, "EOF"),
            TokenKind::Error => write!(f, "ERR"),
        }
    }
}
