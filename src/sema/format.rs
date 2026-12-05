//! f 文字列の書式指定（`f"{x:>10.3f}"` の `:` の後）。型検査（`Rule::Format`）とコード生成の両方が使う。
//!
//! 文法は Python の `[[fill]align][sign][#][0][width][grouping][.precision][type]` で、型は
//! `d b o x X e E f F g G % s` だけを読む（判断11）。Python にある `z`、型 `n`・`c`、3.14 の小数部の区切り
//! （`.3,f`）は読まない。
//!
//! 型に使えるか（`spec_fits`）は、Python が ValueError・TypeError にする組み合わせと、Python と同じ文字列を
//! 作れない組み合わせ（ASCII でない詰め文字）を除く。使えるものはすべて、ランタイム（runtime/format.hpp）が
//! python3 と同じ文字列にする。

use crate::sema::types::Type;

/// 書式指定を読んだもの。`fill` は詰め文字で、書いていなければ `' '`、詰め文字を書かずに幅の前に `0` を
/// 書いたら `'0'`（Python と同じ）。`zero` は幅の前の `0` を書いたか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatSpec {
    pub fill: char,
    pub align: Option<char>,
    pub sign: Option<char>,
    pub alt: bool,
    pub zero: bool,
    pub width: Option<u32>,
    pub grouping: Option<char>,
    pub precision: Option<u32>,
    pub kind: Option<char>,
}

/// 空の書式。
impl Default for FormatSpec {
    fn default() -> FormatSpec {
        FormatSpec {
            fill: ' ',
            align: None,
            sign: None,
            alt: false,
            zero: false,
            width: None,
            grouping: None,
            precision: None,
            kind: None,
        }
    }
}

/// 幅と精度の上限。ランタイムの `std::to_chars` の精度は C++ の int で、Python も float の精度がこれを
/// 越えると ValueError にする。
const MAX_NUMBER: u32 = i32::MAX as u32;

/// Python の書式指定の文法で読む。読めなければ None。
pub fn parse_format_spec(spec: &str) -> Option<FormatSpec> {
    let cs: Vec<char> = spec.chars().collect();
    let at = |i: usize| cs.get(i).copied();
    let is_align = |c: char| matches!(c, '<' | '>' | '=' | '^');
    let mut s = FormatSpec::default();
    let mut i = 0;
    let mut fill_given = false;
    if at(1).is_some_and(is_align) {
        (s.fill, s.align, fill_given, i) = (cs[0], Some(cs[1]), true, 2);
    } else if at(0).is_some_and(is_align) {
        (s.align, i) = (Some(cs[0]), 1);
    }
    if let Some(c @ ('+' | '-' | ' ')) = at(i) {
        (s.sign, i) = (Some(c), i + 1);
    }
    if at(i) == Some('#') {
        (s.alt, i) = (true, i + 1);
    }
    if at(i) == Some('0') {
        // 詰め文字を書いていれば、Python はこの 0 を幅の一部として読む。どちらでも幅の値は同じ。
        (s.zero, i) = (true, i + 1);
        if !fill_given {
            s.fill = '0';
        }
    }
    s.width = number(&cs, &mut i)?;
    if let Some(c @ (',' | '_')) = at(i) {
        (s.grouping, i) = (Some(c), i + 1);
    }
    if at(i) == Some('.') {
        i += 1;
        s.precision = Some(number(&cs, &mut i)??);
    }
    if let Some(c) = at(i) {
        if !"dboxXeEfFgG%s".contains(c) {
            return None;
        }
        (s.kind, i) = (Some(c), i + 1);
    }
    (i == cs.len()).then_some(s)
}

/// i から続く ASCII の数字を読む。数字がなければ Some(None)、`MAX_NUMBER` を越えれば None。
fn number(cs: &[char], i: &mut usize) -> Option<Option<u32>> {
    let start = *i;
    let mut v: u32 = 0;
    while let Some(d) = cs.get(*i).and_then(|c| c.to_digit(10)) {
        v = v.checked_mul(10)?.checked_add(d)?;
        if v > MAX_NUMBER {
            return None;
        }
        *i += 1;
    }
    Some((*i > start).then_some(v))
}

/// zonk した型 t に使えるか（判断11）。
///
/// - int：型なしと `d`（精度なし）、`b o x X`（精度と `,` なし。`_` は4桁ごと）、`e E f F g G %`（float に
///   して書く）。
/// - float：`e E f F g G %` と、精度のない型なし（Python の型なしの精度は `g` と違う規則で、扱わない）。
/// - str：型なしと `s`。符号・`#`・`0`・`,`・`_`・`=` の整列は使えない（Python も 0 以外は ValueError）。
/// - bool と、そのほかの型：空の書式だけ（Python は bool を int として書き、ほかは TypeError にする）。
///
/// 詰め文字は ASCII だけ（ランタイムの詰め文字は1バイト）。
pub fn spec_fits(spec: &FormatSpec, t: &Type) -> bool {
    let float_kind = |k: char| "eEfFgG%".contains(k);
    if !spec.fill.is_ascii() {
        return false;
    }
    match t {
        Type::Int => match spec.kind {
            None | Some('d') => spec.precision.is_none(),
            Some('b' | 'o' | 'x' | 'X') => spec.precision.is_none() && spec.grouping != Some(','),
            Some(k) => float_kind(k),
        },
        Type::Float => match spec.kind {
            None => spec.precision.is_none(),
            Some(k) => float_kind(k),
        },
        Type::Str => {
            matches!(spec.kind, None | Some('s'))
                && spec.sign.is_none()
                && !spec.alt
                && !spec.zero
                && spec.grouping.is_none()
                && spec.align != Some('=')
        }
        _ => *spec == FormatSpec::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_fit() {
        let s = parse_format_spec("*^+#010,.3f").unwrap();
        assert_eq!(
            (s.fill, s.align, s.sign, s.alt, s.zero),
            ('*', Some('^'), Some('+'), true, true)
        );
        assert_eq!(
            (s.width, s.grouping, s.precision, s.kind),
            (Some(10), Some(','), Some(3), Some('f'))
        );
        assert_eq!(parse_format_spec(">10").unwrap().width, Some(10));
        assert!(parse_format_spec("abc").is_none() && parse_format_spec("10.2q").is_none());
        let p = |x| parse_format_spec(x).unwrap();
        assert!(!spec_fits(&p("d"), &Type::Float) && spec_fits(&p("f"), &Type::Int));
        assert!(!spec_fits(&p(".3"), &Type::Float) && spec_fits(&p(">8"), &Type::Float));
        assert!(!spec_fits(&p(">5"), &Type::Bool) && !spec_fits(&p("+"), &Type::Str));
    }

    /// Python の parse_internal_render_format_spec と同じに読む。
    #[test]
    fn parse_like_python() {
        let p = |x| parse_format_spec(x).unwrap();
        assert_eq!(p(""), FormatSpec::default());
        assert_eq!(FormatSpec::default().fill, ' ');
        // 2文字目が整列なら1文字目は詰め文字。
        assert_eq!((p("<<").fill, p("<<").align), ('<', Some('<')));
        assert_eq!(
            (p("0=5").fill, p("0=5").align, p("0=5").zero),
            ('0', Some('='), false)
        );
        // 詰め文字を書かずに 0 を書くと、詰め文字は 0。書いていれば 0 は幅の一部。
        assert_eq!(
            (p("05").fill, p("05").align, p("05").zero),
            ('0', None, true)
        );
        assert_eq!((p(">05").fill, p(">05").align), ('0', Some('>')));
        assert_eq!((p(" >05").fill, p(" >05").width), (' ', Some(5)));
        assert_eq!((p("0").zero, p("0").width), (true, None));
        assert_eq!((p("00").zero, p("00").width), (true, Some(0)));
        assert_eq!(p("_b").grouping, Some('_'));
        assert_eq!(p(" ").sign, Some(' '));
        assert_eq!(p(".0").precision, Some(0));
        assert_eq!(p("%").kind, Some('%'));
        assert_eq!(p("★>5").fill, '★');
        for bad in [
            ",_",
            "_,",
            ",,",
            ".",
            "5.",
            ".f",
            "z",
            "zf",
            "n",
            "c",
            "5d5",
            "+-",
            "##",
            "<<<",
            ".3,f",
            "4294967296",
            ".4294967296",
            "99999999999999999999",
        ] {
            assert!(parse_format_spec(bad).is_none(), "{bad}");
        }
        // 幅と精度は C++ の int に収まるものだけ。
        assert_eq!(p("2147483647").width, Some(2147483647));
        assert!(parse_format_spec("2147483648").is_none());
        assert!(parse_format_spec(".2147483648f").is_none());
    }

    #[test]
    fn fits_by_type() {
        let fits = |x: &str, t: Type| spec_fits(&parse_format_spec(x).unwrap(), &t);
        // int
        for ok in [
            "5", "<5", "=+5", " ", "05", ",", "_", "#d", "b", "#x", "_X", "#_o", ".2f", "e", "%",
            "G",
        ] {
            assert!(fits(ok, Type::Int), "int {ok}");
        }
        for bad in [".2", ".2d", ",x", ",b", "s", ".1s"] {
            assert!(!fits(bad, Type::Int), "int {bad}");
        }
        // float
        for ok in [
            "5", "+", "08", ",", "_", "#", ".3f", "#.0e", "#g", ",.2%", "=10.1E", "F",
        ] {
            assert!(fits(ok, Type::Float), "float {ok}");
        }
        for bad in [".3", "d", "x", "b", "s", "#.2"] {
            assert!(!fits(bad, Type::Float), "float {bad}");
        }
        // str
        for ok in ["5", "<5", "^5", ">5", "*^7", ".2", "s", ">5.1s"] {
            assert!(fits(ok, Type::Str), "str {ok}");
        }
        for bad in ["=5", "05", "+", " ", "-", "#", ",", "_", "d", "f", ".2f"] {
            assert!(!fits(bad, Type::Str), "str {bad}");
        }
        // bool とコンテナと関数には、空でない書式は使えない。
        for t in [
            Type::Bool,
            Type::None,
            Type::list(Type::Int),
            Type::dict(Type::Str, Type::Int),
            Type::set(Type::Int),
            Type::Tuple(vec![Type::Int]),
            Type::var_tuple(Type::Int),
            Type::func(vec![], Type::Int),
        ] {
            assert!(!fits(">5", t.clone()) && !fits("s", t.clone()), "{t:?}");
        }
        // ランタイムの詰め文字は1バイト。
        assert!(!fits("★>5", Type::Int) && !fits("★^5", Type::Str));
    }
}
