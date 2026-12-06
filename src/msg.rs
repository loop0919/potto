//! 利用者に見せるコンパイル時の文言。文言はすべてここに置く。

// 診断の表示（diag.rs）の決まった語。
pub fn severity_error() -> String {
    "エラー".to_string()
}
pub fn severity_warning() -> String {
    "警告".to_string()
}
pub fn hint_word() -> String {
    "ヒント".to_string()
}

pub fn undefined(name: &str) -> String {
    format!("{name} は定義されていません")
}
pub fn out_of_block(name: &str, kind: &str) -> String {
    format!("{name} は {kind} の中でしか使えません")
}
pub fn out_of_block_label() -> String {
    "ここで作られています".to_string()
}
pub fn partial_branch(name: &str) -> String {
    format!("{name} は if の一部の枝でしか作られていません")
}
pub fn partial_branch_help() -> String {
    "すべての枝で代入するか、if の前で作ってください".to_string()
}
pub fn local_before_assign(name: &str, line: usize) -> String {
    format!("{name} はこの関数の変数です（{line}行目で代入しています）")
}
pub fn local_before_assign_help(name: &str) -> String {
    format!("外の {name} を書き換えるなら、関数の先頭に global {name} と書いてください")
}
/// 入れ子の def を、その def 文より前に使った（Python では UnboundLocalError）。
pub fn used_before_def(name: &str, line: usize) -> String {
    format!("{name} を定義する前に使っています（{line}行目で定義しています）")
}
/// `local_before_assign` のヒント。外の name が、外側の関数の変数のとき。
pub fn local_before_assign_nonlocal_help(name: &str) -> String {
    format!("外の {name} を書き換えるなら、関数の先頭に nonlocal {name} と書いてください")
}
pub fn nonlocal_unbound(name: &str) -> String {
    format!("{name} は外側の関数の変数ではありません")
}
/// 入れ子の def が読み書きする外側の関数の変数に、値が入る前に、その def を使った。
pub fn nested_before_assign(name: &str, func: &str) -> String {
    format!("{name} に値が入る前に {func} を使っています")
}
pub fn lambda_later(name: &str) -> String {
    format!("無名関数の中では、後で代入する {name} は使えません")
}
pub fn lambda_later_help() -> String {
    "再帰には def を使ってください".to_string()
}
/// 内包表記の後の for で値が入る名前を、それより前の for の in や if で読んだ。
pub fn comp_target_before(name: &str) -> String {
    format!("{name} は内包表記の for で値が入る前に使えません")
}
pub fn type_mismatch(expected: &str, actual: &str) -> String {
    format!("型が合いません：{expected} と {actual}")
}
pub fn type_mismatch_primary(actual: &str) -> String {
    format!("ここで {actual} として使っています")
}
pub fn type_mismatch_secondary(expected: &str) -> String {
    format!("ここで {expected} になっています")
}
pub fn type_change(name: &str, old: &str, new: &str) -> String {
    format!("{name} は {old} の変数なので、{new} は入れられません")
}
pub fn type_change_help() -> String {
    "別の名前の変数を使ってください".to_string()
}
/// 単項演算子のときは r が None。
pub fn op_types(op: &str, l: &str, r: Option<&str>) -> String {
    match r {
        Some(r) => format!("{op} は {l} と {r} の組み合わせに使えません"),
        None => format!("{op} は {l} に使えません"),
    }
}
pub fn int_literal_too_big() -> String {
    "整数が大きすぎます（64 ビットに収まりません）".to_string()
}
pub fn lambda_habit() -> String {
    "lambda は使えません".to_string()
}
pub fn lambda_habit_help() -> String {
    "x => x * 2 のように書きます".to_string()
}
pub fn ternary_habit() -> String {
    "a if c else b の形は使えません".to_string()
}
pub fn ternary_habit_help() -> String {
    "if c: a else: b のように書きます".to_string()
}
pub fn unsupported(what: &str) -> String {
    format!("{}にはまだ対応していません", word(what))
}
pub fn not_allowed(what: &str) -> String {
    format!("{}は使えません", word(what))
}
/// 助詞の前の語。ASCII の文字で終わる語（`class`、`while の else`）だけ、あとに空白を入れる。
fn word(what: &str) -> String {
    if what.chars().last().is_some_and(|c| c.is_ascii()) {
        format!("{what} ")
    } else {
        what.to_string()
    }
}
pub fn unknown_module(name: &str) -> String {
    format!("{name} は使えません")
}
pub fn no_return_path(ret: &str) -> String {
    format!("型が合いません：{ret} と None")
}
pub fn no_return_path_label() -> String {
    "ここで関数が終わると None を返します".to_string()
}
pub fn unresolved() -> String {
    "型が決まりません".to_string()
}
pub fn tab_indent() -> String {
    "インデントにタブは使えません".to_string()
}
pub fn bad_dedent() -> String {
    "インデントの深さが合いません".to_string()
}
pub fn expected_block() -> String {
    "インデントされたブロックがありません".to_string()
}
pub fn syntax(detail: &str) -> String {
    format!("書き方が正しくありません：{detail}")
}
pub fn unterminated_string() -> String {
    "文字列が閉じていません".to_string()
}
pub fn bad_char(ch: char) -> String {
    format!("使えない文字です：{ch}")
}
/// NFKC で正規化すると True・False・None になる名前（`Ｔｒｕｅ`）。Python でもエラーになる。
pub fn constant_lookalike(written: &str, name: &str) -> String {
    format!("{written} は {name} と同じ名前になるので使えません")
}
pub fn constant_lookalike_help(name: &str) -> String {
    format!("半角で {name} と書いてください")
}
pub fn arg_count(func: &str, expected: usize, actual: usize) -> String {
    format!(
        "{}の引数の数が合いません（{expected} 個のところに {actual} 個）",
        word(func)
    )
}
pub fn unknown_kw(func: &str, kw: &str) -> String {
    format!("{}に {kw} という引数はありません", word(func))
}
pub fn redefined_func(name: &str) -> String {
    format!("{name} はすでに関数として定義されています")
}
pub fn redefined_class(name: &str) -> String {
    format!("{name} はすでにクラスとして定義されています")
}
pub fn mixed_minmax() -> String {
    "min と max には int と float を混ぜて渡せません".to_string()
}
pub fn default_not_const() -> String {
    "既定値には定数しか書けません".to_string()
}
pub fn not_iterable(ty: &str) -> String {
    format!("{ty} は繰り返しに使えません")
}
pub fn immutable_item(ty: &str) -> String {
    format!("{ty} の要素には代入できません")
}
pub fn method_unavailable(ty: &str, name: &str) -> String {
    format!("{ty} の {name} は使えません")
}
pub fn unhashable(ty: &str) -> String {
    format!("{ty} は辞書のキーや集合の要素にできません")
}
/// spec は f 文字列の `:` の後に書いた書式（`.2f` など）。
pub fn bad_format_spec(spec: &str, ty: &str) -> String {
    format!("書式 \"{spec}\" は {ty} に使えません")
}
/// what は繰り返しの値を作った関数の名前（`keys` など）。ジェネレータ式は `genexp_value`。
pub fn iter_value(what: &str) -> String {
    format!(
        "{}の値は、for や sum などにそのまま渡してください",
        word(what)
    )
}
/// 変数に入れたジェネレータ式。ほかの繰り返しの値と違い、for などには置けない（引数だけ）。ヒントは
/// `iter_value_help`。
pub fn genexp_value() -> String {
    "ジェネレータ式は list や sum などの関数の引数にそのまま書いてください".to_string()
}
pub fn iter_value_help() -> String {
    "何度も使うなら list(...) で包んでください".to_string()
}
pub fn genexp_needs_parens() -> String {
    "ジェネレータ式をほかの引数と並べるときは ( ) で囲んでください".to_string()
}
pub fn func_escape() -> String {
    "関数の値をここには入れられません".to_string()
}
pub fn default_func_value_help() -> String {
    "既定値のある引数も、関数の値として使うときは省けません".to_string()
}
pub fn func_escape_help() -> String {
    "関数の値は、引数に渡すか、一度だけ代入する変数に入れて使います".to_string()
}
pub fn tuple_index(i: i64, n: usize) -> String {
    format!("添字 {i} は長さ {n} のタプルの範囲外です")
}
pub fn bad_input_type(name: &str) -> String {
    format!("input: に書ける型ではありません：{name}")
}
/// input: に `list[int]` と書いたときのヒント。
pub fn input_list_help(elem: &str) -> String {
    format!("配列は [{elem}; N] のように、要素の型と個数を書きます")
}
/// input: に `tuple[int, str]` と書いたときのヒント。
pub fn input_tuple_help() -> String {
    "タプルは (int, str) のように書きます".to_string()
}
/// ループの中の、値のない型注釈（毎回のくり返しで値が消えるので、書けなくしている）。
pub fn bare_ann_in_loop() -> String {
    "ループの中では、値のない型注釈は書けません".to_string()
}
pub fn bare_ann_in_loop_help(name: &str, ann: &str) -> String {
    format!("`{name}: {ann} = …` のように値を書くか、ループの前に書いてください")
}
pub fn return_outside() -> String {
    "関数の外では return は使えません".to_string()
}
pub fn inclusive_misplaced() -> String {
    "= を付けられるのは range の始まりと終わりだけです".to_string()
}
/// `__init__` の外（ほかのメソッドか、`__init__` の中の入れ子の def）で、フィールドでない `self.name` に
/// 代入した。
pub fn field_outside_init(name: &str) -> String {
    format!(
        "フィールド {name} は、__init__ の中の self.{name} = ... か、クラスの直下の型注釈で作ります"
    )
}
pub fn field_unset(name: &str) -> String {
    format!("__init__ が self.{name} に値を入れずに終わる道があります")
}
pub fn field_before_set(name: &str) -> String {
    format!("self.{name} に値を入れる前に読んでいます")
}
pub fn self_before_fields() -> String {
    "__init__ ですべてのフィールドに値を入れる前に、self を使っています".to_string()
}
pub fn init_return_value() -> String {
    "__init__ では値を返せません".to_string()
}
pub fn method_without_self(name: &str) -> String {
    format!("メソッド {name} に self の引数がありません")
}
/// 特殊メソッド name の引数の数が n でない。
pub fn special_arity(name: &str, n: usize) -> String {
    format!("{name} は self を含めて {n} 個の引数で書きます")
}
pub fn field_method_clash(name: &str) -> String {
    format!("{name} はメソッドの名前なので、フィールドの名前にできません")
}
/// `__init__` のあるクラスの直下の、値のある型注釈（`unsupported("クラス変数")`）のヒント。
pub fn field_in_init_help(name: &str) -> String {
    format!("インスタンスのフィールドは、__init__ の中で self.{name} = ... と書きます")
}
/// ty はクラスの名前。
pub fn no_attribute(ty: &str, name: &str) -> String {
    format!("{ty} に {name} というフィールドやメソッドはありません")
}
/// dataclass の、既定値のあるフィールドより後にある、既定値のないフィールド name。
pub fn dataclass_default_order(name: &str) -> String {
    format!("既定値のないフィールド {name} は、既定値のあるフィールドより前に書きます")
}
/// ty は表示できないクラスの名前。ヒントは、表示の位置なら `printable_help`、リストやタプルの中と dataclass の
/// フィールドなら `repr_help`。
pub fn not_printable(ty: &str) -> String {
    format!("{ty} は表示できません")
}
pub fn printable_help() -> String {
    "表示するクラスには、__str__ か __repr__ を書きます".to_string()
}
pub fn repr_help() -> String {
    "リストやタプルの中や dataclass のフィールドとして表示するクラスには、__repr__ が要ります"
        .to_string()
}
/// クラスを含む型の `unhashable` のヒント。
pub fn class_hash_help() -> String {
    "__eq__ を書いたクラスと dataclass を辞書のキーや集合の要素にするには、__hash__ も書きます"
        .to_string()
}
/// クラスの大小の比べ（`op_types`）と、並べられない並べ替え・sorted・min・max のヒント。
pub fn class_lt_help() -> String {
    "大小を比べるクラスには __lt__ を書きます。使えるのは <、>、並べ替え、min、max です".to_string()
}
/// `op_types("is", …)` のヒント。
pub fn is_help() -> String {
    "is は同じクラスのオブジェクトどうしにだけ使えます".to_string()
}
/// None を変数・引数・フィールドに入れた。
pub fn none_value() -> String {
    "None は変数やフィールドに入れられません".to_string()
}
/// `none_value` と `is None` のヒント。
pub fn none_value_help() -> String {
    "第1段階の potto では、None は値を返さない関数の戻り値としてだけ使えます".to_string()
}
/// potto がパニックした（potto の不具合）。2行目に、パニックの文言と起きた場所。
pub fn internal_panic(message: &str, location: Option<&str>) -> String {
    match location {
        Some(at) => format!("potto の内部エラーです。\n  {message}（{at}）"),
        None => format!("potto の内部エラーです。\n  {message}"),
    }
}
/// 型検査が診断を出さずに失敗した（potto の不具合）。
pub fn internal_no_diagnostic() -> String {
    "potto の内部エラーです（型検査が理由を示さずに失敗しました）".to_string()
}

// プログラムをコンパイルして動かすとき（driver.rs）の文言。
pub fn cannot_create_dir(path: &str) -> String {
    format!("{path} を作れません")
}
pub fn cannot_start(program: &str) -> String {
    format!("{program} を起動できません")
}
pub fn cxx_failed(stderr: &str) -> String {
    format!("g++ が失敗しました:\n{stderr}")
}
pub fn no_pipe() -> String {
    "プログラムとのパイプを作れませんでした".to_string()
}
pub fn run_timeout(secs: u64) -> String {
    format!("{secs} 秒たっても終わらないので止めました")
}

// potto コマンド（cli.rs・cache.rs）の文言。
pub fn gxx_not_found() -> String {
    "g++ が見つかりません。g++ を入れるか、環境変数 POTTO_CXX で場所を指定してください".to_string()
}
/// g++ が失敗した。保存した C++ と g++ の出力のパスを、1行ずつ添える。
pub fn internal_error(cpp: &str, log: &str) -> String {
    format!("potto の内部エラーです。生成した C++ と g++ の出力を保存しました。\n  {cpp}\n  {log}")
}
pub fn cannot_read(path: &str, error: &str) -> String {
    format!("{path} を読めません：{error}")
}
pub fn cannot_write(path: &str, error: &str) -> String {
    format!("{path} に書き込めません：{error}")
}
/// コンパイルした実行ファイルを起動できない。
pub fn cannot_run(path: &str, error: &str) -> String {
    format!("{path} を起動できません：{error}")
}
pub fn cannot_write_stdout(error: &str) -> String {
    format!("標準出力に書き込めません：{error}")
}
pub fn no_cache_dir() -> String {
    "キャッシュの置き場所が決まりません。環境変数 POTTO_CACHE_DIR で指定してください".to_string()
}
/// ソースが UTF-8 でない（`cannot_read` の理由）。
pub fn not_utf8() -> String {
    "UTF-8 ではありません".to_string()
}
/// 入出力のエラーの理由。よくあるものは日本語にし、まれなものは OS の文言のまま。
pub fn io_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    let text = match e.kind() {
        K::NotFound => "ファイルがありません",
        K::PermissionDenied => "権限がありません",
        K::AlreadyExists => "すでにあります",
        K::IsADirectory => "ディレクトリです",
        K::NotADirectory => "途中にディレクトリでないものがあります",
        K::DirectoryNotEmpty => "ディレクトリが空ではありません",
        K::InvalidData => "中身が正しくありません（UTF-8 でないなど）",
        K::InvalidFilename => "ファイル名が正しくありません",
        K::StorageFull => "ディスクがいっぱいです",
        K::QuotaExceeded => "使える容量の上限を超えました",
        K::FileTooLarge => "ファイルが大きすぎます",
        K::ReadOnlyFilesystem => "読み取り専用のファイルシステムです",
        K::ResourceBusy | K::ExecutableFileBusy => "ほかのプログラムが使っています",
        K::BrokenPipe => "読む側が先に終わりました",
        K::Interrupted => "中断されました",
        K::TimedOut => "時間切れになりました",
        K::OutOfMemory => "メモリが足りません",
        K::UnexpectedEof => "途中で終わっています",
        K::WriteZero => "途中から書き込めなくなりました",
        K::Unsupported => "この環境では使えない操作です",
        _ => return e.to_string(),
    };
    text.to_string()
}
/// `potto build -o` の出力先が、元のファイルと同じ。
pub fn out_is_source(path: &str) -> String {
    format!("{path} は元のファイルです。別の出力先を指定してください")
}
/// `potto build` の出力の1行目（`// ` は呼ぶ側が付ける）。
pub fn build_banner(version: &str) -> String {
    format!("potto v{version} で変換したコードです: https://github.com/loop0919/potto")
}

// `potto --help` の説明と、引数の誤り。clap の文言は使わない。
pub fn help_about() -> String {
    "Python に似た書き方のプログラムを、AtCoder に提出できる C++ に変換します".to_string()
}
pub fn help_run() -> String {
    "コンパイルして実行します（標準入出力はそのまま通します）".to_string()
}
pub fn help_build() -> String {
    "提出用の C++ を出力します".to_string()
}
pub fn help_check() -> String {
    "エラーと警告だけを表示します".to_string()
}
pub fn help_file() -> String {
    "プログラムのファイル（.pto）".to_string()
}
pub fn help_out() -> String {
    "出力先のファイル（なければ標準出力）".to_string()
}
pub fn help_help() -> String {
    "この説明を表示します".to_string()
}
pub fn help_version() -> String {
    "版を表示します".to_string()
}
/// 引数の名前（`<ファイル>` のように表示する）。clap が `&'static str` を求めるので文字列のまま返す。
pub fn value_file() -> &'static str {
    "ファイル"
}
pub fn value_out() -> &'static str {
    "出力先"
}
pub fn usage_top() -> String {
    "potto <コマンド> <ファイル>".to_string()
}
pub fn usage_run() -> String {
    "potto run <ファイル>".to_string()
}
pub fn usage_build() -> String {
    "potto build <ファイル> [-o <出力先>]".to_string()
}
pub fn usage_check() -> String {
    "potto check <ファイル>".to_string()
}
/// 引数の誤りのあとに出す1行。
pub fn usage_line(usage: &str) -> String {
    format!("使い方：{usage}")
}
/// `potto --help` の形（clap の help_template）。
pub fn help_template_top() -> String {
    "{about}\n\n使い方：{usage}\n\nコマンド：\n{subcommands}\n\nオプション：\n{options}".to_string()
}
/// `potto run --help` などの形（clap の help_template）。
pub fn help_template_sub() -> String {
    "{about}\n\n使い方：{usage}\n\n引数：\n{positionals}\n\nオプション：\n{options}".to_string()
}
pub fn arg_missing_command() -> String {
    "コマンドを書いてください（run・build・check）".to_string()
}
pub fn arg_unknown_command(name: &str) -> String {
    format!("{name} というコマンドはありません（run・build・check）")
}
pub fn arg_missing(what: &str) -> String {
    format!("{what} を書いてください")
}
pub fn arg_unknown(arg: &str) -> String {
    format!("使えない引数です：{arg}")
}
pub fn arg_no_value(arg: &str) -> String {
    format!("{arg} の値がありません")
}
pub fn arg_invalid() -> String {
    "引数の書き方が正しくありません".to_string()
}

// `syntax(detail)` に渡す detail の文言。
pub fn detail_no_attr_name() -> String {
    "`.` のあとに名前がありません".to_string()
}
pub fn detail_no_expr() -> String {
    "式がありません".to_string()
}
pub fn detail_trailing() -> String {
    "式のあとに読めないものがあります".to_string()
}
pub fn detail_positional_after_keyword() -> String {
    "名前つき引数の後に、位置で渡す引数があります".to_string()
}
pub fn detail_fstring_brace() -> String {
    "f 文字列の { が閉じていません".to_string()
}
/// f 文字列の文字の部分に、`}}` でない `}` を書いた（Python では文法エラー）。
pub fn detail_fstring_lone_close() -> String {
    "f 文字列の } は }} と書いてください".to_string()
}
/// f 文字列の `{ }` の中に、`:`・`!`・`}` より前の式がない（Python では文法エラー）。
pub fn detail_fstring_empty() -> String {
    "f 文字列の { } の中に式がありません".to_string()
}
pub fn detail_missing(token: &str) -> String {
    format!("`{token}` がありません")
}
pub fn detail_bad_target() -> String {
    "代入できない式です".to_string()
}
pub fn detail_no_name() -> String {
    "名前がありません".to_string()
}
pub fn detail_no_type() -> String {
    "型がありません".to_string()
}
pub fn detail_compound_in_line() -> String {
    "同じ行のあとに複合文は書けません".to_string()
}
pub fn detail_unexpected_indent() -> String {
    "ここにインデントは置けません".to_string()
}
pub fn detail_bad_param() -> String {
    "引数の書き方が正しくありません".to_string()
}
pub fn detail_no_decorated_def() -> String {
    "デコレータのあとに def か class がありません".to_string()
}
pub fn detail_bad_input_line() -> String {
    "input: の各行は 名前, 名前: 型 の形で書きます".to_string()
}
/// 同じ名前つき引数を2回書いた（Python では文法エラー）。
pub fn detail_repeated_kw(name: &str) -> String {
    format!("`{name}=` を2回以上書いています")
}
/// 同じ名前の引数を2回書いた（Python では文法エラー）。
pub fn detail_duplicate_param(name: &str) -> String {
    format!("引数 {name} が2回書かれています")
}
/// `global x`・`nonlocal x`（keyword）より前に、同じ関数（かモジュール）で x を使った（Python では
/// 文法エラー）。
pub fn detail_used_before_declaration(keyword: &str, name: &str) -> String {
    format!("{keyword} {name} より前に {name} を使っています")
}
/// 関数の引数の名前に global を書いた（Python では文法エラー）。
pub fn detail_global_param(name: &str) -> String {
    format!("引数 {name} に global を書いています")
}
/// 同じ関数で、同じ名前に global と nonlocal の両方を書いた（Python では文法エラー）。
pub fn detail_global_and_nonlocal(name: &str) -> String {
    format!("{name} に global と nonlocal の両方を書いています")
}
/// 関数の中で `global x`・`nonlocal x`（keyword）と書いた x に、型注釈を書いた（Python では文法エラー）。
pub fn detail_annotated_declaration(keyword: &str, name: &str) -> String {
    format!("{keyword} の {name} には型注釈を書けません")
}
/// 同じ引数に、位置引数と名前つき引数の両方で値を渡した（Python では TypeError）。
pub fn detail_arg_twice(name: &str) -> String {
    format!("`{name}` に値を2回渡しています")
}
/// `\x`・`\u`・`\U` のあとの16進の数字が足りない（Python では文法エラー）。
pub fn detail_short_escape(esc: &str, digits: usize) -> String {
    format!("`{esc}` のあとには16進の数字が {digits} 桁要ります")
}
/// `\U` で書いた値が Unicode の文字の範囲を超えている（Python では文法エラー）。
pub fn detail_escape_range(esc: &str) -> String {
    format!("`{esc}` は Unicode の文字の範囲を超えています")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        assert_eq!(undefined("x"), "x は定義されていません");
        assert_eq!(out_of_block("i", "for"), "i は for の中でしか使えません");
        assert_eq!(
            local_before_assign("n", 3),
            "n はこの関数の変数です（3行目で代入しています）"
        );
        assert_eq!(type_mismatch("int", "str"), "型が合いません：int と str");
        assert_eq!(
            op_types("+", "int", Some("str")),
            "+ は int と str の組み合わせに使えません"
        );
        assert_eq!(op_types("-", "str", None), "- は str に使えません");
        assert_eq!(
            arg_count("f", 2, 3),
            "f の引数の数が合いません（2 個のところに 3 個）"
        );
        assert_eq!(tuple_index(5, 2), "添字 5 は長さ 2 のタプルの範囲外です");
        assert_eq!(
            iter_value("keys"),
            "keys の値は、for や sum などにそのまま渡してください"
        );
        assert_eq!(
            genexp_value(),
            "ジェネレータ式は list や sum などの関数の引数にそのまま書いてください"
        );
        assert_eq!(
            syntax(&detail_fstring_lone_close()),
            "書き方が正しくありません：f 文字列の } は }} と書いてください"
        );
        assert_eq!(
            syntax(&detail_fstring_empty()),
            "書き方が正しくありません：f 文字列の { } の中に式がありません"
        );
        assert_eq!(func_escape(), "関数の値をここには入れられません");
        assert_eq!(
            comp_target_before("y"),
            "y は内包表記の for で値が入る前に使えません"
        );
        assert_eq!(
            genexp_needs_parens(),
            "ジェネレータ式をほかの引数と並べるときは ( ) で囲んでください"
        );
        assert_eq!(
            unsupported("内包表記の for で a[i] に入れる書き方"),
            "内包表記の for で a[i] に入れる書き方にはまだ対応していません"
        );
        assert_eq!(
            lambda_later("fib"),
            "無名関数の中では、後で代入する fib は使えません"
        );
        // what が ASCII の文字で終わるときだけ、あとに空白を入れる。
        assert_eq!(unsupported("リスト"), "リストにはまだ対応していません");
        assert_eq!(unsupported("f 文字列"), "f 文字列にはまだ対応していません");
        assert_eq!(
            unsupported("* による展開"),
            "* による展開にはまだ対応していません"
        );
        assert_eq!(unsupported("class"), "class にはまだ対応していません");
        assert_eq!(
            unsupported("入れ子の def"),
            "入れ子の def にはまだ対応していません"
        );
        assert_eq!(unsupported("is"), "is にはまだ対応していません");
        assert_eq!(not_allowed("while の else"), "while の else は使えません");
        assert_eq!(not_allowed("try"), "try は使えません");
        assert_eq!(no_return_path("int"), "型が合いません：int と None");
        assert_eq!(
            internal_panic("式の型がない", Some("src/codegen/mod.rs:1:2")),
            "potto の内部エラーです。\n  式の型がない（src/codegen/mod.rs:1:2）"
        );
        assert_eq!(bad_char('$'), "使えない文字です：$");
        assert_eq!(
            input_list_help("int"),
            "配列は [int; N] のように、要素の型と個数を書きます"
        );
        assert_eq!(input_tuple_help(), "タプルは (int, str) のように書きます");
        assert_eq!(
            bare_ann_in_loop_help("x", "int"),
            "`x: int = …` のように値を書くか、ループの前に書いてください"
        );
        assert_eq!(
            inclusive_misplaced(),
            "= を付けられるのは range の始まりと終わりだけです"
        );
    }
}
