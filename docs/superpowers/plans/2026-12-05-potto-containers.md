# potto コンテナ 実装計画（第1段階の計画2）

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** リスト・辞書・集合・内包表記・スライス・無名関数・f 文字列の書式・文字列のメソッド・`input:` の配列・入れ子の `def` を使う potto のプログラムを、Python と同じ結果で `potto run` と `potto build` にかけられるようにする。

**Architecture:** 計画1の段（字句解析 → 構文解析 → 名前解決 → 型推論 → C++ 生成）に、それぞれ足す。型に `list`・`dict`・`set`・長さの決まらないタプル・関数・繰り返しを足す。ランタイムには、参照カウントで共有するコンテナ（`pt::List`・`pt::Dict`・`pt::Set`・`pt::VTuple`）と、`next(out)` で要素を1つずつ出す繰り返しの部品を足す。コード生成では、`for` の繰り返しをすべて1つの関数 `each` で書く。無名関数と入れ子の def は C++ のラムダにする。

**Tech Stack:** 計画1と同じ（Rust 2024 / rustc 1.95.0、g++ 15.2.0 の `-std=gnu++23`、比較に python3）。依存は足さない。

**Spec:** `docs/superpowers/specs/2026-12-05-potto-design.md`

**前の計画:** `docs/superpowers/plans/2026-12-05-potto-skeleton.md`。作りと名前はこれに従う。持ち越しの `docs/superpowers/plans/2026-12-05-potto-skeleton-carryover.md` の「計画2」の節は、すべてこの計画の Task に入れた。

## この計画の範囲

計画1の表の「2. コンテナ」にあたる。
終えると、ABC の A〜C 問題の多くと、D 問題のうち `collections`・`Heap`・`bisect` を使わないものが書ける。

| 入れるもの | Task |
| --- | --- |
| 持ち越した字句・構文の直し（f 文字列の閉じ忘れ、文字列の並置、`u` と `b` の接頭辞、`0x_ff`、名前つき引数の後の位置引数、`del`） | 1 |
| 型 `list`・`dict`・`set`・`tuple[T, ...]`・関数・繰り返し、それらの型注釈 | 2 |
| ランタイムのリスト・辞書・集合と表示 | 3, 4 |
| リストの式と文、メソッド、型の決まらない呼び出しの扱い | 5, 6 |
| 関数ごとに型を1つにする（2026-12-05 の作者の決定） | 6B |
| 辞書と集合 | 7 |
| `list`・`tuple`・`set`・`dict`・`sorted`・`sum`・`min`・`max`・`any`・`all`・`enumerate`・`zip`・`reversed`・値としての `range` | 8 |
| スライス | 9 |
| 文字列のメソッドと `bin` | 10 |
| 無名関数、関数を値として渡すこと、`map`・`filter`、`key=`・`reverse=` | 11 |
| 内包表記とジェネレータ式 | 12 |
| f 文字列の書式 | 13 |
| `input:` の配列とタプル | 14 |
| 入れ子の `def` と `nonlocal` | 15 |
| README、測定、提出の大きさ、持ち越しの更新 | 16 |

入れないもの：`deque`・`defaultdict`・`Counter`・`Heap`・`bisect`・`math`・`itertools`・`INF`（計画4）、`class`（計画3）、`zip(*a)` などの `*` による展開（`print(*a)` は入れる）、スライスへの代入、`is`。

### この計画で設計者が決めたこと

作者に確かめてもらうため、まとめておく。

1. 繰り返しの値（`map`・`filter`・`zip`・`enumerate`・`reversed`・`for` の外の `range`・`d.keys()`・`d.values()`・`d.items()`・ジェネレータ式）は、`for`、`list()` などの関数、`print(*...)`、`in`、分解（`n, m = map(int, input().split())`）にそのまま渡す。変数に入れるとエラーにする（Python のイテレータは一度しか回せず、取っておく書き方は誤答のもとになるため）。（実行中に変更）ジェネレータ式は、Task 12 で `list`・`sum` などの関数と `str.join`・`list.extend` の引数にだけ書けるようにした。
2. 関数の値（無名関数、def の名前、`int` などの組み込み関数の名前）は、引数に渡すか、一度だけ代入する変数に入れて使う。リストに入れたり、戻り値にしたりはできない。C++ のラムダが、なくなった変数を指さないようにするためである。
3. 無名関数と入れ子の def も、モジュール直下の def と同じく、型を1つに決める。（2026-12-05 に作者が「関数ごとに1つの型」を選んだ。設計書の「型」の節。モジュール直下の def は Task 6B で1つの型にする）
4. 空のリスト・辞書・集合の要素の型が最後まで決まらなければ int にする。要素が1つも入らないので、出力は変わらない。
5. `tuple(a)` は長さの決まらないタプル `tuple[int, ...]` になる。決まった長さのタプル（`tuple[int, int]`）とは別の型である。
6. 集合の演算の結果の順：`a | b` は a の順の後に b にだけある要素、`a & b` と `a - b` は a の順、`a ^ b` は a にだけある要素の後に b にだけある要素。
7. `d.get(k)`（既定値なし）は使えない。None を値として持てないため（設計書の「型」の節）。
8. 辞書にないキーの読み出しは、build でも止める。探して見つからなかったときに返せる値がなく、検査に費用もかからないため。分解の数の違いと、スライスの step の 0 も同じ理由で build でも止める。
9. （取りやめ。Task 6 で入れたが、Task 6B で関数ごとに型を1つにしたので、型の決まらない呼び出しを後回しにする仕組みは要らない。`x = []; add(x)` の x の型は、add の引数の型との単一化で決まる）
10. 入れ子の def から、後で定義する入れ子の def は呼べない。自分自身、前に定義した入れ子の def、外側の def、モジュール直下の def は呼べる。
11. f 文字列の書式は、fill・align・符号・`#`・`0`・幅・`,`・`_`・`.精度` と、型 `d b o x X e E f F g G % s` を扱う。float に型を書かずに精度だけを書く書式（`{x:.3}`）と、bool への空でない書式は使えない。
12. 文字列のメソッドと書式の幅は、str をバイト列とする計画1の判断に従う。大文字・小文字・数字・英字として扱うのは ASCII だけで、幅もバイトで数える。
13. 文字列の範囲外の添字の文言を `添字 {i} は長さ {n} の文字列の範囲外です` に変える。リストの文言（設計書の例「長さ 5 のリストの範囲外です」）と揃えるため。
14. `sum` に空の float のリストを渡すと `0.0` を出す。Python は `0` を出す。型から結果の型を決めるので、そろえられない。持ち越しの「設計書との食い違い」に書き、作者に確かめる（Task 16）。

## Global Constraints

- 計画1の Global Constraints をすべて引き継ぐ。Rust と依存、g++ のフラグと警告、利用者に見せる文は日本語で `src/msg.rs` にまとめること、g++ のエラーを見せないこと、Python と意味を変えないこと、CC0、問題文を入れないこと、コミットの形、版 `0.1.0`、str をバイト列とすること。
- リスト・辞書・集合は、代入・引数・戻り値・要素として入れたときに共有する。`b = a` の後の `b.append(1)` で `a` も変わる。`[[0] * m] * n` の内側のリストも共有する（Python と同じ）。
- メモリは参照カウントで回収する。カウントは非アトミックでよい（スレッドを使わない）。循環した参照は回収しなくてよい（設計書の「生成する C++」）。
- 要素を読むとき（`a[i]`、`a[i][j]`、`d[k]`）は、要素をコピーしない。`list[str]` の `s[i][j]` で行の文字列をコピーすると、2000×2000 の盤面で時間切れになる。コピーするのは、変数・一時変数・引数に入れるときだけである。
- コンテナのハンドルの `const` は、中身の変更を妨げない。中身を変えるメソッドも `const` にする（`g[u].append(v)` を、参照で返した要素に対して呼べるように）。
- 辞書と集合を回す順は、入れた順である。
- 新しいランタイムのヘッダーも、tests/runtime.rs の組み合わせ（`POTTO_CHECKED` の 0 と 1、`-O0` と `-O2`、UBSan）で警告なく通ること。ヘッダーを足したら `runtime/potto.hpp` と `src/driver.rs` の埋め込みの一覧に、`core, int, float, str, list, dict, iter, io, print, format, main` の順で並べる。
- テストの期待値は手で書かず、python3 で作る。Python としても動くプログラムは `# expect: python` にする。要素が2つ以上の集合を出力するもの（順が Python と違う）と、potto だけの書き方（`=>`、if 式、`input:`）を使うものは `.out` にする。その `.out` は、`=>` を `lambda` に直すなどした Python で作る（集合の順だけは、上の判断6に従って手で並べる）。
- `unsupported(what)` の `what` に使う語は次のとおり：`* による展開`、`デコレータ`、`class`、`is`、`この del`、`この型注釈`、`この添字`、`bytes`、`スライスへの代入`、`ここでのジェネレータ式`、`既定値のない get`、`後で定義する入れ子の def の呼び出し`、`書式の中の {}`、`f 文字列の変換（!r など）`、`メソッドを値として使うこと`、`この関数を値として使うこと`、`後で定義する入れ子の def を値として使うこと`（実行中に追加）、`内包表記の for で a[i] に入れる書き方`（実行中に追加）。計画1の `リスト`・`辞書`・`集合`・`内包表記`・`無名関数`・`スライス`・`f 文字列`・`入れ子の def`・`nonlocal`・`関数を値として使うこと`・`del`・`この for`・`このメソッド` は、その書き方を通すか、下の新しいメッセージに置き換える。（実行中に追加）このうち `スライス`（`a[0:1, 1]` のような添字の中のスライス）、`入れ子の def`（モジュール直下の if や for の中の def）、`このメソッド`（`sys.stdin.readline` などのモジュールの属性）は、計画1のまま残した。

## メッセージ

コンパイル時（`src/msg.rs`）。`{ty}` は `TypeStore::display` の文字列である。

| 関数 | 文言 |
| --- | --- |
| `not_iterable(ty)` | `{ty} は繰り返しに使えません` |
| `immutable_item(ty)` | `{ty} の要素には代入できません` |
| `unhashable(ty)` | `{ty} は辞書のキーや集合の要素にできません` |
| `method_unavailable(ty, name)` | `{ty} の {name} は使えません` |
| `iter_value(what)` | `{what} の値は、for や sum などにそのまま渡してください`（what が ASCII で終わらなければ空白なし。`unsupported` と同じ `word`）。ヒント（`iter_value_help()`）`何度も使うなら list(...) で包んでください` |
| `func_escape()` | `関数の値をここには入れられません`。ヒント（`func_escape_help()`）`関数の値は、引数に渡すか、一度だけ代入する変数に入れて使います` |
| `bad_format_spec(spec, ty)` | `書式 "{spec}" は {ty} に使えません` |
| `nonlocal_unbound(name)` | `{name} は外側の関数の変数ではありません` |
| `local_before_assign` のヒント（外側が関数のとき。`local_before_assign_nonlocal_help(name)`） | `外の {name} を書き換えるなら、関数の先頭に nonlocal {name} と書いてください` |
| `detail_positional_after_keyword()` | `名前つき引数の後に、位置で渡す引数があります`（`syntax(detail)` に入れる） |
| `detail_fstring_brace()` | `f 文字列の { が閉じていません`（`syntax(detail)` に入れる） |
| `genexp_needs_parens()`（実行中に追加） | `ジェネレータ式をほかの引数と並べるときは ( ) で囲んでください` |
| `genexp_value()`（実行中に追加） | `ジェネレータ式は list や sum などの関数の引数にそのまま書いてください`（変数に入れたジェネレータ式に、`iter_value` の代わりに出す。ジェネレータ式は for などに置けないため）。ヒントは `iter_value_help()` |
| `comp_target_before(name)`（実行中に追加） | `{name} は内包表記の for で値が入る前に使えません` |
| `lambda_later(name)`（実行中に追加） | `無名関数の中では、後で代入する {name} は使えません`。ヒント（`lambda_later_help()`）`再帰には def を使ってください` |
| `default_func_value_help()`（実行中に追加） | `既定値のある引数も、関数の値として使うときは省けません`（既定値のある def を関数の値として使い、引数の数が合わないときの `type_mismatch` のヒント） |
| `used_before_def(name, line)`（実行中に追加） | `{name} を定義する前に使っています（{line}行目で定義しています）` |
| `nested_before_assign(name, func)`（実行中に追加） | `{name} に値が入る前に {func} を使っています` |
| `detail_used_before_declaration(keyword, name)`（実行中に追加） | `{keyword} {name} より前に {name} を使っています`（keyword は `global` か `nonlocal`。`syntax(detail)` に入れる） |
| `detail_global_param(name)`（実行中に追加） | `引数 {name} に global を書いています`（`syntax(detail)` に入れる） |
| `detail_global_and_nonlocal(name)`（実行中に追加） | `{name} に global と nonlocal の両方を書いています`（`syntax(detail)` に入れる） |
| `detail_annotated_declaration(keyword, name)`（実行中に追加） | `{keyword} の {name} には型注釈を書けません`（`syntax(detail)` に入れる） |
| `detail_fstring_lone_close()`（実行中に追加） | `f 文字列の } は }} と書いてください`（f 文字列の文字の部分の、`}}` でない `}`。`syntax(detail)` に入れる） |
| `detail_fstring_empty()`（実行中に追加） | `f 文字列の { } の中に式がありません`（`{}`・`{:>3}`・`{!r}` のように、`:`・`!`・`}` より前に式がない。`syntax(detail)` に入れる） |
| `arg_count(func, expected, actual)`・`unknown_kw(func, kw)`（実行中に変更） | 計画1の文言のまま、func の後の空白を `word` で付ける（func が ASCII で終わらなければ空白なし）。名前でない関数の値を呼んだときの func は `無名関数` か `関数` |

`iter_value` の `what` は、作った関数の名前（`range`、`enumerate`、`zip`、`reversed`、`map`、`filter`、`keys`、`values`、`items`）。（実行中に変更）ジェネレータ式は `iter_value` ではなく `genexp_value` にした。
`sum` などを使えない型に使ったときは、計画1の `op_types` の単項の形（`sum は list[str] に使えません`）を使う。

実行時（ランタイム。`{file}:{line}: 実行時エラー: {message}` の形は計画1のまま）。
`{repr}` は Python の `repr` と同じ文字列である。

| 場面 | message | build でも止めるか |
| --- | --- | --- |
| リストと可変長タプルの範囲外の添字 | `添字 {i} は長さ {n} のリストの範囲外です` | いいえ |
| 文字列の範囲外の添字（計画1から変更） | `添字 {i} は長さ {n} の文字列の範囲外です` | いいえ |
| 空のリストからの `pop` | `空のリストから取り出せません` | いいえ |
| 辞書にないキー（`d[k]`、`pop`、`del`） | `辞書にないキーです：{repr}` | はい |
| 集合にない要素（`remove`） | `集合にない要素です：{repr}` | はい |
| リストにない値（`remove`、`index`） | `リストにない値です：{repr}` | はい |
| 文字列が見つからない（`index`） | `文字列の中に {repr} がありません` | はい |
| 空の区切りでの `split` | `split に空の区切りは使えません` | はい |
| 分解の数の違い | `値の数が合いません（{expected} 個のところに {actual} 個）` | はい |
| 空の並びの `min`・`max` | `{min か max} に空の並びを渡しました` | はい |
| スライスの step が 0 | `スライスの step に 0 は使えません` | はい |
| 辞書を回している途中のキーの増減 | `繰り返しの途中で辞書のキーを足したり消したりしました` | いいえ |
| 集合を回している途中の要素の増減 | `繰り返しの途中で集合の要素を足したり消したりしました` | いいえ |
| 繰り返しの値の分解で、値が多すぎる（実行中に追加。N + 1 個目までしか取り出さない） | `値の数が合いません（{N} 個のところに {N + 1} 個以上）` | はい |
| `sort` の `key=` が並べているリストを変えた（実行中に追加） | `並べ替えの途中でリストを変えました` | はい |
| `ljust`・`rjust`・`center` の詰め文字が1バイトでない（実行中に追加） | `詰め文字は1バイトの文字列にしてください` | はい |
| 関数の値を入れるモジュールの変数を、入れる前に def の中から呼んだ（実行中に追加） | `関数を入れる前の変数を呼びました` | はい |

## Review Focus

1. 回している途中のコンテナの変更。リストの `for` の中での `append`・`del`・変数への別のリストの代入が Python と同じ順で要素を出し、辞書と集合のキーの増減は run で止まること（Task 5 の `list_for_mutation`、Task 7 の `err_dict_iter`・`err_set_iter`）。
2. 参照の共有。`b = a`、関数に渡したリストの変更、`[[0] * m] * n`、`a += b` と `a = a + b` の違い、`a[:]` と `copy()` による複製（Task 5 の `list_sharing`、Task 6 の `list_methods`、Task 9 の `slices`）。
3. 表示。入れ子のコンテナ、引用符を含む文字列、float・bool の要素、空の辞書と集合、要素1つのタプル、`print(*a)` が Python の `print` と同じ文字列になること（Task 3・4 のランタイムのテスト、Task 5 の `list_basic`、Task 7 の `dict_basic`）。
4. 並べ替え。同じキーの要素の順（`reverse=True` でも保つ）、`key` を要素ごとに先頭から1回ずつ呼ぶこと、タプルやリストの辞書順（Task 11 の `sort_key`）。
5. スライス。負の step、範囲外の端の切り詰め、`s[::-1]`、step 0 のエラー（Task 9 の `slices`・`err_slice_step`）。

## ファイルの構成

| ファイル | 役割 |
| --- | --- |
| `src/sema/types.rs` | 型（Task 2） |
| `src/sema/format.rs`（新） | f 文字列の書式の読み取りと、型に合うかの判定。型検査とコード生成の両方が使う（Task 13） |
| `src/sema/infer/container.rs`（新） | リスト・辞書・集合のリテラル、添字、スライス、代入の左辺 |
| `src/sema/infer/method.rs`（新） | メソッドの型付け |
| `src/sema/infer/iter.rs`（新） | 繰り返しの要素の型、繰り返しを受け取る組み込み関数、内包表記、繰り返しの値の置き場所の検査 |
| `src/sema/infer/value.rs`（新） | 無名関数、関数の値、関数の値の置き場所の検査 |
| `src/sema/infer/nested.rs`（新） | 入れ子の def |
| `src/codegen/container.rs`（新） | コンテナのリテラル・添字・スライス・メソッドの生成 |
| `src/codegen/iter.rs`（新） | `each`、繰り返しを受け取る関数、内包表記の生成 |
| `src/codegen/value.rs`（新） | 無名関数・関数の値・入れ子の def の生成 |
| `runtime/list.hpp`（新） | `pt::List`・`pt::VTuple` と、その繰り返し |
| `runtime/dict.hpp`（新） | ハッシュ、`pt::Dict`・`pt::Set` と、その繰り返し |
| `runtime/iter.hpp`（新） | 繰り返しの部品（range・enumerate・zip・reversed・map・filter・ジェネレータ式）と、それを受け取る関数（並べ替えを含む） |
| `runtime/format.hpp`（新） | f 文字列の書式 |
| `runtime/tests/containers_test.cpp`（新） | 新しいヘッダーの単体テスト。tests/runtime.rs が runtime_test.cpp と同じ組み合わせで動かす |

---

### Task 1: 字句と構文の持ち越し

**Files:**
- Modify: `src/syntax/lexer.rs`、`src/syntax/parser/expr.rs`、`src/syntax/parser/stmt.rs`、`src/syntax/ast.rs`、`src/msg.rs`

**Interfaces:**
- Produces: `StmtKind::Del(Vec<Expr>)`（dump は `(del 式 ...)`）。`msg::detail_positional_after_keyword()`、`msg::detail_fstring_brace()`。並んだ文字列リテラルは1つの `ExprKind::Str` か `ExprKind::FString` になる。

- [ ] **Step 1: 失敗するテストを書く**

`src/syntax/parser/expr.rs` のテストに：

```rust
assert_eq!(ex(r#""a" "b""#).0, r#""ab""#);
assert_eq!(ex(r#""a" f"{x}" 'c'"#).0, r#"(fstr "a" x "c")"#);
assert_eq!(ex(r#"u"a""#).0, r#""a""#);
assert_eq!(ex(r#"b"a""#).1, vec![msg::unsupported("bytes")]);
assert_eq!(ex(r#"rb"a""#).1, vec![msg::unsupported("bytes")]);
assert_eq!(ex("0x_ff").0, "255");
assert_eq!(ex("0o_17").0, "15");
assert_eq!(ex("0b_1").0, "1");
assert_eq!(ex("f(k=1, 2)").1, vec![msg::syntax(&msg::detail_positional_after_keyword())]);
assert!(ex("f(k=1, *a)").1.is_empty()); // Python でも書ける
assert_eq!(ex(r#"f"{d["k"]}""#).0, r#"(fstr (index d "k"))"#); // Python 3.12 からの書き方
assert_eq!(ex(r#"f"{x:(}""#).0, r#"(fstr (fmt x "("))"#);
assert_eq!(ex(r#"f"\{x}""#).0, r#"(fstr "\\" x)"#); // Python と同じく \ のあとの { は式の始まり
assert_eq!(ex(r#"f"{x!r}""#).1, vec![msg::unsupported("f 文字列の変換（!r など）")]);
assert_eq!(ex(r#"f"{x:{w}}""#).1, vec![msg::unsupported("書式の中の {}")]);
```

`src/syntax/parser/stmt.rs` のテストに：

```rust
let (d, errs) = md("x = f\"{a\"\ny = 1");
assert_eq!(errs, vec![msg::syntax(&msg::detail_fstring_brace())]);
assert!(d.ends_with("(assign y 1)"), "{d}"); // 次の行は崩れない
assert_eq!(md("del a[i], d[k]").0, "(del (index a i) (index d k))");
assert_eq!(md("del x").0, "(del x)"); // 拒むのは型検査
```

計画1の `del にはまだ対応していません` を確かめるテスト（stmt.rs の `md("del x\ny = 1")` と `md("if a: del x\nz = 1")`）は、上のテストに置き換える。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib syntax`
- [ ] **Step 3: 字句解析を直す**
  - f 文字列の式の部分の引用符は、同じ行で閉じる文字列なら中身ごと読み飛ばす（`f"{d["k"]}"`）。閉じない文字列で、その引用符が f 文字列と同じ引用符なら、そこで f 文字列を終え、`syntax(detail_fstring_brace())` を出す。`}` のないまま行末（三重引用符の f 文字列では文字列の終わり）に来たときも同じにする。残りの行は普通に読む。
  - 書式の部分（`:` の後）では `(` を数えない。書式の中の `{` は `unsupported("書式の中の {}")` にし、書式を空として続ける。
  - 式の部分の最上位の `!`（`!=` でないもの）は `unsupported("f 文字列の変換（!r など）")` にし、`!` から後を捨てて続ける。
  - `u` の接頭辞は普通の文字列と同じにする。`b`・`rb`・`br`（大文字も）は `unsupported("bytes")` を1つだけ出し、空の文字列のトークンにする（構文解析は続ける）。
  - `0x_ff`・`0o_17`・`0b_1` のように、基数の接頭辞の直後の `_` を受け付ける（Python と同じ）。
- [ ] **Step 4: 構文解析を直す**
  - 文字列のトークンが並んだら、1つにつなぐ。どれかが f 文字列なら f 文字列に、すべて普通の文字列なら `ExprKind::Str` にする。
  - 名前つき引数の後に位置引数があれば `syntax(detail_positional_after_keyword())` を出す（`*a` は可）。
  - `del` 文を `StmtKind::Del` として読む（`,` 区切り）。型検査とコード生成は Task 5・7 で対応する。それまでは型検査で `unsupported("この del")` を出す。
- [ ] **Step 5: 通ることを確かめる** — `cargo test`
- [ ] **Step 6: コミット** — `fix: f 文字列の閉じ忘れと文字列の並置などを Python と同じに読む`

---

### Task 2: コンテナと関数の型

**Files:**
- Modify: `src/sema/types.rs`、`src/sema/infer/stmt.rs`（`ann_type`）、`src/codegen/names.rs`（`cpp_type`）

**Interfaces:**
- Produces:

```rust
pub enum Type {
    Var(TyVar), Int, Float, Bool, Str, None, Tuple(Vec<Type>),
    List(Box<Type>),
    Dict(Box<Type>, Box<Type>),
    Set(Box<Type>),
    /// 長さの決まらないタプル（`tuple(a)`、`tuple[int, ...]`）。
    VarTuple(Box<Type>),
    /// 関数の値。引数の型と戻り値の型。
    Func(Vec<Type>, Box<Type>),
    /// その場で使う繰り返し（map の結果など）。要素の型。
    Iter(Box<Type>),
}
impl Type {
    pub fn list(t: Type) -> Type;  pub fn dict(k: Type, v: Type) -> Type;  pub fn set(t: Type) -> Type;
    pub fn var_tuple(t: Type) -> Type;  pub fn func(params: Vec<Type>, ret: Type) -> Type;  pub fn iter(t: Type) -> Type;
}
```

  - `display`：`list[int]`、`dict[str, list[int]]`、`set[int]`、`tuple[int, ...]`、`(int, str) => bool`、`() => int`、`Iterator[int]`。
  - `cpp_type`：`pt::List<T>`、`pt::Dict<K, V>`、`pt::Set<T>`、`pt::VTuple<T>`、`std::function<R(P1, P2)>`、`Iter` は `auto`（一時変数にだけ使う）。
  - `ann_type`：`list[T]`、`dict[K, V]`、`set[T]`、`tuple[T, ...]`、引数のない `list`・`dict`・`set`（要素は新しい型変数）。それ以外（`Callable`、引数のない `tuple`、`list[int, int]`）は `unsupported("この型注釈")`。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/types.rs`：

```rust
let mut s = TypeStore::new();
let sp = Span::default();
let a = s.fresh();
s.unify(&Type::list(a.clone()), &Type::list(Type::Int), sp).unwrap();
assert_eq!(s.display(&a), "int");
assert_eq!(s.display(&Type::dict(Type::Str, Type::list(Type::Int))), "dict[str, list[int]]");
assert_eq!(s.display(&Type::set(Type::Int)), "set[int]");
assert_eq!(s.display(&Type::var_tuple(Type::Int)), "tuple[int, ...]");
assert_eq!(s.display(&Type::func(vec![Type::Int, Type::Str], Type::Bool)), "(int, str) => bool");
assert_eq!(s.display(&Type::func(vec![], Type::Int)), "() => int");
assert_eq!(s.display(&Type::iter(Type::Int)), "Iterator[int]");
assert!(s.unify(&Type::list(Type::Int), &Type::set(Type::Int), sp).is_err());
assert!(s.unify(&Type::var_tuple(Type::Int), &Type::Tuple(vec![Type::Int]), sp).is_err());
assert!(s.unify(&Type::func(vec![Type::Int], Type::Int), &Type::func(vec![], Type::Int), sp).is_err());
let c = s.fresh();
assert!(s.unify(&c, &Type::list(c.clone()), sp).is_err()); // 出現検査
```

`src/codegen/names.rs`：

```rust
assert_eq!(cpp_type(&Type::list(Type::list(Type::Int))), "pt::List<pt::List<pt::i64>>");
assert_eq!(cpp_type(&Type::dict(Type::Str, Type::Int)), "pt::Dict<pt::Str, pt::i64>");
assert_eq!(cpp_type(&Type::set(Type::Bool)), "pt::Set<bool>");
assert_eq!(cpp_type(&Type::var_tuple(Type::Float)), "pt::VTuple<double>");
assert_eq!(cpp_type(&Type::func(vec![Type::Int, Type::Str], Type::Bool)), "std::function<bool(pt::i64, pt::Str)>");
```

`src/sema/infer/tests.rs`：

```rust
assert_eq!(
    errs("def f(a: list[int], d: dict[str, set[int]]):\n    return 0\nx: int = f(1, 2)\n")[0],
    "型が合いません：list[int] と int"
);
assert_eq!(errs("x: tuple[int, ...] = 1\n"), vec!["型が合いません：tuple[int, ...] と int"]);
assert_eq!(errs("def f(a: Callable):\n    pass\n"), vec!["この型注釈にはまだ対応していません"]);
```

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib types names infer`
- [ ] **Step 3: 実装する** — `unify`・`occurs`・`zonk`・`is_resolved` を新しい型に広げる。`Func` は引数の数が違えば失敗する。
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: リスト・辞書・集合・関数の型を足す`

---

### Task 3: ランタイムのリスト

**Files:**
- Create: `runtime/list.hpp`、`runtime/tests/containers_test.cpp`
- Modify: `runtime/core.hpp`（文言）、`runtime/str.hpp`（文字列の添字の文言）、`runtime/print.hpp`、`runtime/potto.hpp`、`src/driver.rs`（埋め込み）、`tests/runtime.rs`、`tests/programs/err_index.err`

**Interfaces:**
- Produces（C++、名前空間 `pt`）：

```cpp
template <class T> class List {          // 共有するハンドル。コピーは同じリストを指す
 public:
  List();                                // 新しい空のリスト
  List(std::initializer_list<T> xs);
  i64 len() const;
  const T& get(i64 i) const;             // 負の添字は後ろから。run では範囲を検査する。参照はリストを変えるまで有効
  void set(i64 i, T v) const;
  void append(T v) const;
  T pop() const;  T pop(i64 i) const;
  void insert(i64 i, T v) const;         // Python と同じく、範囲の外は端に寄せる
  void extend(const List& b) const;      // a.extend(a) も可
  void erase(i64 i) const;               // del a[i]
  void remove(const T& v) const;  i64 index(const T& v) const;  i64 count(const T& v) const;
  void reverse() const;  void clear() const;  List copy() const;
  List repeat(i64 n) const;              // a * n。n <= 0 なら空。要素はハンドルごとコピーする（中のリストは共有）
  void repeat_in_place(i64 n) const;     // a *= n
};
template <class T> List<T> operator+(const List<T>&, const List<T>&);     // 新しいリスト
template <class T> bool operator==(const List<T>&, const List<T>&);
template <class T> auto operator<=>(const List<T>&, const List<T>&);    // 辞書順
template <class T> class VTuple;          // 長さの決まらないタプル。List の読み出しの部分（len・get・==・<=>・+）だけを持つ
template <class T> VTuple<T> to_vtuple(const List<T>&);
// 繰り返し：next(out) は次の要素を out に入れて true、なければ false。
auto iter(const List<T>&);  auto iter(const VTuple<T>&);  auto iter(const Str&);   // 文字列は1バイトずつの Str
template <std::size_t N, class T> std::array<T, N> unpack(const List<T>&);       // VTuple も。数が違えば実行時エラー
Str repr(...);   // すべての値の型。文字列は repr_str、それ以外は to_str と同じ
Str to_str(const List<T>&);  Str to_str(const VTuple<T>&);  bool truthy(const List<T>&);  bool truthy(const VTuple<T>&);
```

  - リストの繰り返しは、元のハンドルのコピーを持ち、毎回いまの長さと比べる（Python のリストの反復子と同じ）。
  - `list[bool]` の中身に `std::vector<bool>` を使わない（`get` が参照を返せないため）。

- [ ] **Step 1: 失敗するテストを書く**

`runtime/tests/containers_test.cpp` に、runtime_test.cpp と同じ `CHECK` で次を書く。期待値は python3 で確かめる。

```cpp
pt::List<i64> a{1, 2, 3};
auto b = a; b.append(4);
CHECK(a.len() == 4 && a.get(-1) == 4);                       // 共有
auto g = pt::List<pt::List<i64>>{pt::List<i64>{0}}.repeat(3);
g.get(0).append(1);
CHECK(pt::to_str(g) == "[[0, 1], [0, 1], [0, 1]]");
pt::List<i64> c{5};
c.insert(-100, 0); c.insert(100, 9);
CHECK(pt::to_str(c) == "[0, 5, 9]");
c.extend(c);
CHECK(pt::to_str(c) == "[0, 5, 9, 0, 5, 9]" && c.count(5) == 2 && c.index(9) == 2);
c.remove(5); CHECK(pt::to_str(c) == "[0, 9, 0, 5, 9]");
CHECK(c.pop(0) == 0 && c.pop() == 9);
CHECK((pt::List<i64>{1, 2} < pt::List<i64>{1, 2, 0}) && (pt::List<i64>{2} > pt::List<i64>{1, 9}));
CHECK(pt::to_str(pt::List<i64>{1} + pt::List<i64>{2}) == "[1, 2]");
CHECK(pt::to_str(pt::List<Str>{"a", "it's", "\n"}) == "['a', \"it's\", '\\n']");
CHECK(pt::to_str(pt::List<f64>{0.1, 1e-05, 3.0}) == "[0.1, 1e-05, 3.0]");
CHECK(pt::to_str(pt::List<bool>{true, false}) == "[True, False]");
CHECK(pt::to_str(pt::List<std::tuple<i64, Str>>{{1, "a"}}) == "[(1, 'a')]");
CHECK(pt::to_str(pt::List<i64>{}) == "[]" && !pt::truthy(pt::List<i64>{}));
CHECK(pt::to_str(pt::to_vtuple(pt::List<i64>{1})) == "(1,)" && pt::to_str(pt::to_vtuple(pt::List<i64>{})) == "()");
pt::List<i64> d{0};                                          // for x in d: if x < 3: d.append(x + 1)
auto it = pt::iter(d); i64 x;
while (it.next(x)) if (x < 3) d.append(x + 1);
CHECK(pt::to_str(d) == "[0, 1, 2, 3]");
auto [p, q] = pt::unpack<2>(pt::List<i64>{7, 8});
CHECK(p == 7 && q == 8);
```

tests/runtime.rs に、containers_test.cpp を runtime_test.cpp と同じ組み合わせで動かすテストを足す。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --test runtime`
- [ ] **Step 3: `runtime/list.hpp` を書き、`print.hpp` に `repr`・`to_str`・`truthy` を足す** — 中身は `struct Box { i64 rc; std::vector<...> v; }` を指すポインタ1つ。範囲外の添字・空の `pop` の文言は core.hpp の関数にする（上の「メッセージ」）。文字列の添字の文言もここで変え、`tests/programs/err_index.err` を `添字 5 は長さ 3 の文字列の範囲外です` に直す。
- [ ] **Step 4: 通ることを確かめる** — `cargo test --test runtime` と `cargo test --test programs -- err_index`
- [ ] **Step 5: コミット** — `feat: ランタイムに共有するリストを足す`

---

### Task 4: ランタイムの辞書と集合

**Files:**
- Create: `runtime/dict.hpp`
- Modify: `runtime/print.hpp`、`runtime/core.hpp`、`runtime/potto.hpp`、`src/driver.rs`、`runtime/tests/containers_test.cpp`

**Interfaces:**
- Consumes: Task 3 の `List`・`VTuple`・`repr`。
- Produces：

```cpp
u64 hash(i64);  u64 hash(bool);  u64 hash(const Str&);  u64 hash(const std::tuple<T...>&);  u64 hash(const VTuple<T>&);
template <class K, class V> class Dict {  // 共有するハンドル。入れた順を保つ
 public:
  Dict();  Dict(std::initializer_list<std::pair<K, V>>);
  i64 len() const;  bool contains(const K& k) const;
  const V& get(const K& k) const;         // ないキーは実行時エラー（build でも）
  V get_or(const K& k, V def) const;
  void set(K k, V v) const;               // あれば値だけ書き換える（順は変えない）。なければ最後に足す
  V pop(const K& k) const;  V pop_or(const K& k, V def) const;
  V setdefault(K k, V def) const;
  void erase(const K& k) const;           // del d[k]
  void clear() const;  Dict copy() const;
};
template <class T> class Set {            // 共有するハンドル。入れた順を保つ
 public:
  Set();  Set(std::initializer_list<T>);
  i64 len() const;  bool contains(const T&) const;
  void add(T) const;  void remove(const T&) const;  void discard(const T&) const;
  void clear() const;  Set copy() const;
  void update_or(const Set&) const;  void update_and(const Set&) const;  void update_sub(const Set&) const;  void update_xor(const Set&) const;
};
Set<T> operator|(...), operator&(...), operator-(...), operator^(...);   // 結果の順は「設計者が決めたこと」の6
bool operator==(const Dict&, const Dict&);  bool operator==(const Set&, const Set&);  // 順によらない
auto iter(const Dict&);  auto dict_values(const Dict&);  auto dict_items(const Dict&);  auto iter(const Set&);
```

  - 作りは CPython の辞書と同じ形にする：入れた順の要素の配列と、開番地法の索引の表。消した要素は印を付け、印が半分を超えたら詰め直す。消してから入れ直したキーは最後に回る。
  - ハッシュは splitmix64 で、実行ごとに変わる種を混ぜる。回す順は入れた順なので、種は出力に表れない。
  - 繰り返しは、キーを足すか消した回数を数え、run では、要素を取りに行くたび（最後の要素の後も含む）に始めと比べる。違えば上の文言で止める（Python と同じ時点）。
  - 実行時エラーの文言はキーを `repr` で書く。`repr` は print.hpp にあるので、宣言を dict.hpp より前に置く。

- [ ] **Step 1: 失敗するテストを書く**（containers_test.cpp。期待値は python3 で確かめる）

```cpp
pt::Dict<Str, i64> d{{"b", 1}, {"a", 2}};
d.set("b", 3); d.set("c", 4);
CHECK(pt::to_str(d) == "{'b': 3, 'a': 2, 'c': 4}");          // 上書きは順を変えない
d.erase("b"); d.set("b", 5);
CHECK(pt::to_str(d) == "{'a': 2, 'c': 4, 'b': 5}");          // 消して入れ直すと最後
CHECK(d.get_or("z", 7) == 7 && d.pop_or("z", 8) == 8 && d.setdefault("a", 9) == 2);
pt::Dict<i64, i64> big;
for (i64 i = 0; i < 100000; ++i) { big.set(i, i); if (i % 2) big.erase(i - 1); }
CHECK(big.len() == 50000 && big.get(99999) == 99999 && !big.contains(0));
CHECK((pt::Dict<i64, i64>{{1, 2}, {3, 4}} == pt::Dict<i64, i64>{{3, 4}, {1, 2}}));
CHECK(pt::to_str(pt::Dict<std::tuple<i64, Str>, bool>{{{1, "a"}, true}}) == "{(1, 'a'): True}");
CHECK(pt::to_str(pt::Dict<i64, pt::List<i64>>{}) == "{}");
pt::Set<i64> s{3, 1}; s.add(2); s.add(1);
CHECK(pt::to_str(s) == "{3, 1, 2}");
pt::Set<i64> t{5, 2, 7};
CHECK(pt::to_str(pt::Set<i64>{2} | t) == "{2, 5, 7}" && pt::to_str(t & pt::Set<i64>{7, 5}) == "{5, 7}");
CHECK(pt::to_str(t - pt::Set<i64>{2}) == "{5, 7}" && pt::to_str(t ^ pt::Set<i64>{7, 9}) == "{5, 2, 9}");
CHECK(pt::to_str(pt::Set<i64>{}) == "set()" && (pt::Set<i64>{1, 2} == pt::Set<i64>{2, 1}));
auto it = pt::dict_items(pt::Dict<i64, Str>{{1, "x"}});
std::tuple<i64, Str> kv;
CHECK(it.next(kv) && (kv == std::tuple<i64, Str>{1, "x"}) && !it.next(kv));
```

- [ ] **Step 2: 失敗を確かめる** — `cargo test --test runtime`
- [ ] **Step 3: `runtime/dict.hpp` を書き、`print.hpp` に辞書と集合の `to_str`・`truthy` を足す**
- [ ] **Step 4: 通ることを確かめる** — `cargo test --test runtime`
- [ ] **Step 5: コミット** — `feat: ランタイムに入れた順を保つ辞書と集合を足す`

---

### Task 5: リストの式と文

**Files:**
- Create: `src/sema/infer/container.rs`、`src/codegen/container.rs`、`src/codegen/iter.rs`
- Modify: `src/sema/infer/{mod,expr,stmt}.rs`、`src/sema/checked.rs`、`src/codegen/{mod,expr,stmt}.rs`、`src/msg.rs`、`src/sema/infer/tests.rs`
- Test: `tests/programs/{list_basic,list_sharing,list_for_mutation,eval_order_lists}.pto`、`tests/programs/{err_list_index,err_unpack}.pto`

**Interfaces:**
- Consumes: Task 2 の型、Task 3 の `pt::List`・`iter`・`unpack`。
- Produces:
  - `checked.rs`：`OpImpl::ListIndex`、`OpImpl::VarTupleIndex`（添字の式の id。代入の左辺の添字も同じ鍵）、`OpImpl::ListConcat`、`OpImpl::ListRepeat { list_on_left: bool }`、`OpImpl::ListExtend`（`a += x`、文の id）、`OpImpl::ListRepeatInPlace`（`a *= n`、文の id）、`CmpImpl::Seq`（リストと可変長タプルの比較）、`CmpImpl::In { negate: bool }`（コンテナと繰り返しの中にあるか。どう調べるかは右辺の型で決める）、`BuiltinCall::Len`（リスト・辞書・集合・可変長タプル）。
  - `infer/mod.rs`：`Rule::Elem`（引数は繰り返すもの1つ、結果は要素の型）と `fn elem_of(&mut self, iterable: &Type, span: Span) -> Type`。要素の型：`list[T]`・`set[T]`・`tuple[T, ...]`・`Iterator[T]` は T、`dict[K, V]` は K、`str` は `str`、決まった長さのタプルは要素の型をすべて単一化した型（できなければ `not_iterable`）、それ以外は `not_iterable`。
  - `infer/mod.rs`：`empty_elems: Vec<(Type, Span)>`。空のリテラル（`[]`、のちに `{}`・`set()`）の要素の型変数を覚える。使うのは Task 6。
  - `codegen/iter.rs`：`fn each(&mut self, iter: &Expr, body: &mut dyn FnMut(&mut Gen<'a>, &str))`。要素を1つずつ取り出す C++ のループを書き、`body` に要素を読む C++ の式を渡す。`break` と `continue` がそのまま使えるループにする。`for` の要素の取り出しの直前に、`for` の行を今の行にする（run だけ）。`range(...)` は計画1の `range_for` のまま。
  - `codegen/mod.rs`：`fn capture(&mut self, f: impl FnOnce(&mut Self)) -> String`。`line` で書く文を文字列に集める（`({ ... })` の中身を作るため）。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/infer/tests.rs`（計画1の `unsupported_list` は消す）。`types` はブロックの中の変数（`for` の変数、無名関数の引数、内包表記の変数）も並べるので、それらがあるテストには `fn has_types(src: &str, want: &[&str])`（`types(src)` の行に `want` がすべてあるか）を足して使う。

```rust
assert_eq!(
    types("a = [1, 2]\nb = [[1], []]\nc = a + a\nd = [0] * 3\ne = a[0]\nf = 2 * a\n"),
    "a: list[int]\nb: list[list[int]]\nc: list[int]\nd: list[int]\ne: int\nf: list[int]"
);
// 設計書の「型」の例：引数の型を書かない関数は、呼び出しごとに型が決まる
assert_eq!(types("def first(a):\n    return a[0]\nx = first([1])\ny = first([\"a\"])\n"), "x: int\ny: str");
assert_eq!(errs("a = [1, \"a\"]\n"), vec!["型が合いません：int と str"]);
assert_eq!(errs("a = [1, 2.5]\n"), vec!["型が合いません：int と float"]);
assert_eq!(errs("s = \"ab\"\ns[0] = \"c\"\n"), vec!["str の要素には代入できません"]);
assert_eq!(errs("for x in 5:\n    pass\n"), vec!["int は繰り返しに使えません"]);
assert_eq!(errs("for x in (1, \"a\"):\n    pass\n"), vec!["tuple[int, str] は繰り返しに使えません"]);
has_types("t = 0\nfor d in (1, -1):\n    t += d\n", &["t: int", "d: int"]);
assert!(op_of("a = [1]\nb = a < a\n", "a < a").contains("Seq"));
```

`tests/programs/`（`# expect: python`）：
- `list_basic.pto`：リテラル、負の添字、`a[i] = v`、`a[i] += v`、`g[i][j] = v`、`g[i][j] += 1`、`len`、`in`・`not in`、`+`・`*`（`0` と負の数を含む）、`a += [..]`、`a += "xy"`（`list[str]` に1文字ずつ）、`a *= 2`、比較（`<` と `==`）、入れ子のリストと、引用符を含む文字列・float・bool・タプルを要素にしたリストの `print` と `str`、`if a:`、`del a[i]`、`del g[i][j]`、`print(*a)`、`print(*a, sep=",")`、`print(*[])`、`x, y = [1, 2]`、`a[i], a[j] = a[j], a[i]`、`for x, y in [(1, 2), (3, 4)]:`、`for d in (1, -1):`。
- `list_sharing.pto`：`b = a; b[0] = 9; print(a)`、`g = [[0] * 2] * 3; g[0][0] = 1; print(g)`、関数の引数のリストへの代入が呼び出し側に見えること、`b = a; a += [1]` と `b = a; a = a + [1]` の後の `b`、`a += a`。
- `list_for_mutation.pto`：`for x in a: if x < 3: a += [x + 1]`、`for x in a:` の中の `del a[0]`（Python と同じく要素を飛ばす）、`for x in a:` の中の `a = [7]`（回すのは元のリストのまま）。
- `eval_order_lists.pto`：`a[i] = f()` で、`f` が `global i` を書き換える（Python は値を先に、添字を後に評価する）、`a[0] += g()` で、`g` が `global a` に `a += [0]` する（読み、`g`、書きの順）。

`tests/programs/` の実行時エラー（`.out` と `.err`）：
- `err_list_index.pto`：`a = [1, 2, 3]` の後に `print(a[3])`。`.err` は `err_list_index.pto:2: 実行時エラー: 添字 3 は長さ 3 のリストの範囲外です`。
- `err_unpack.pto`：`x, y = [1, 2, 3]`。`.err` は `err_unpack.pto:1: 実行時エラー: 値の数が合いません（2 個のところに 3 個）`。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer` と `cargo test --test programs -- list_ err_list err_unpack eval_order_lists`
- [ ] **Step 3: 型推論を書く**（`infer/container.rs`）
  - 代入の左辺は、名前・添字・（入れ子の）タプルを受け付ける。
  - `a += x` の右辺は、要素の型が合う繰り返しなら何でもよい（`Rule::Elem`。`a += "xy"` は1文字ずつ足す）。`a = a + b` の `b` はリストだけ。`str`・タプル・可変長タプルの添字への代入は `immutable_item`。
  - `a[i] += v` と `a[i] = v` の添字の型は、読み出しと同じ規則（`Rule::Index` を広げる）で決める。添字は int か bool。
  - 分解の右辺がリストか可変長タプルなら、数は実行時に確かめる。
  - `print(*x)` の `x` は繰り返せること（`Rule::Elem`）を確かめる。`print` 以外の `*` は計画1のまま `unsupported("* による展開")`。
  - `del` は、リストの添字（Task 7 で辞書のキーも）だけを受け付け、ほかは `unsupported("この del")`。
- [ ] **Step 4: 生成を書く**（`codegen/container.rs`、`codegen/iter.rs`）
  - 評価の順は Python に合わせる：代入は値を先に、次に左辺の対象と添字。`a[i] op= v` は、対象と添字、読み出し、`v`、書き込みの順。参照を持ったまま別の式を評価しない（`get` の参照は、その場で使い終える）。
  - `for` は `each` で書く。リストの `for` は、元のハンドルのコピーを回す。
- [ ] **Step 5: 通ることを確かめる** — `cargo test`
- [ ] **Step 6: コミット** — `feat: リストの式と文を型検査して C++ にする`

---

### Task 6: メソッドと、型の決まらない呼び出し

**Files:**
- Create: `src/sema/infer/method.rs`
- Modify: `src/sema/infer/{mod,expr,func}.rs`、`src/sema/checked.rs`、`src/codegen/container.rs`、`src/msg.rs`、`src/sema/infer/tests.rs`
- Test: `tests/programs/list_methods.pto`、`tests/programs/{err_pop_empty,err_list_remove}.pto`

**Interfaces:**
- Consumes: Task 5 の `empty_elems`・`Rule::Elem`。
- Produces:
  - `Rule::Method { name: String, kws: Vec<String> }`。引数は、受け手、位置引数、名前つき引数（`kws` の順）。受け手の型の外側が決まるまで待つ。
  - `checked.rs`：`OpImpl::Method(MethodCall)`（呼び出しの式の id）、`enum MethodCall { List(ListMethod), Dict(DictMethod), Set(SetMethod), Str(StrMethod) }`、`enum ListMethod { Append, Pop, Extend, Insert, Remove, Index, Count, Sort, Reverse, Copy, Clear }`。`DictMethod`・`SetMethod` は Task 7、`StrMethod` は Task 10 で中身を入れる。引数の数による違い（`pop()` と `pop(i)`）は生成で見分ける。
  - `method.rs`：`fn method_rule(&mut self, name: &str, kws: &[String], args: &[(Type, Span)], span: Span) -> Outcome`。受け手の型ごとの関数（`list_method` など）に分ける。知らない名前は `method_unavailable`。`sort` はこの Task では `reverse=` だけ（`key=` は Task 11）。
  - `extend` の引数は、Task 5 の `a += x` の右辺と同じく、要素の型が合う繰り返しなら何でもよい。
  - `infer/mod.rs`：`fn force_round(&mut self) -> bool` と `fn elem_default_round(&mut self) -> bool`。`solve(None)` は、`solve_round` が進まず `default_round` も何も入れないときに `force_round`、それも進まなければ `elem_default_round` を試し、どれかが進めば解き直す。
    - `force_round`：引数の型が決まらずに保留している `Rule::UserCall` のうち、ソースで最も前のものを、今の引数の型（型変数は呼び出し側と共有したまま）でインスタンスにする。
    - インスタンスを探すときは、保存した引数の型と呼び出しの引数の型を zonk して比べる。型変数は同じ変数のときだけ等しい。再帰の呼び出しは、検査中のインスタンスを使う。
    - `into_checked` の前に、zonk した引数の型が同じインスタンスを1つにまとめ、`OpImpl::Call` の番号を付け直す（`renumber_calls`）。
    - `elem_default_round`：`empty_elems` のうち、まだ決まっていない最初の型変数を int にする。
  - 生成：メソッドの呼び出しは、受け手、引数の順に `seq` で評価する（`g[u].append(g.pop())` でも受け手を先に読む）。

- [ ] **Step 1: 失敗するテストを書く**

```rust
assert_eq!(types("a = []\na.append(3)\n"), "a: list[int]"); // 設計書の例
assert_eq!(types("def add(a):\n    a.append(1)\nx = []\nadd(x)\n"), "x: list[int]"); // 持ち越し
assert_eq!(types("x = []\nprint(len(x))\n"), "x: list[int]");
let src = "d = []\ndef f(a, i):\n    if i < 3:\n        a.append(i)\n        f(a, i + 1)\nf(d, 0)\n";
assert_eq!(types(src), "d: list[int]");
assert_eq!(run(src).2.unwrap().instances.len(), 1); // 再帰は同じインスタンス
assert_eq!(errs("a = [1]\na.add(2)\n"), vec!["list[int] の add は使えません"]);
assert_eq!(errs("a = [1]\na.append(\"x\")\n"), vec!["型が合いません：int と str"]);
```

`tests/programs/list_methods.pto`（`# expect: python`）：すべてのリストのメソッド（`pop()` と `pop(i)` と負の `i`、`insert` の端、`extend`、`remove`、`index`、`count`、`sort()`、`sort(reverse=True)`、`reverse`、`copy` の後に元を変えても複製は変わらないこと、`clear`）、`b = a; b.append(1); print(a)`、関数の中の `append` が呼び出し側に見えること、`g = [[], [], []]; g[1].append(2)`、`a.append(a.pop())`、`print(a.append(1))`（`None`）。

実行時エラー：
- `err_pop_empty.pto`：`a = []`、`a.append(1)`、`a.pop()`、`a.pop()`。`.err` は4行目で `空のリストから取り出せません`。
- `err_list_remove.pto`：`a = [1]`、`a.remove(2)`。`.err` は2行目で `リストにない値です：2`。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer` と `cargo test --test programs -- list_methods err_pop err_list_remove`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: リストのメソッドと、型の決まらない呼び出しの検査を入れる`

---

### Task 6B: 関数ごとに型を1つにする

作者の決定（2026-12-05）：関数の型は、関数ごとに1つに決まる（設計書の「型」の節）。計画1の「呼び出しごとのインスタンス」と、Task 6 の型の決まらない呼び出しの仕組みを取り除く。

**Files:**
- Modify: `src/sema/infer/{func,mod,expr}.rs`、`src/sema/checked.rs`、`src/codegen/{mod,expr,names}.rs`、`src/msg.rs`（使わなくなった文言を消す）、`src/sema/infer/tests.rs`、`src/codegen/tests.rs`
- Modify: 引数の型の違う呼び出しや、インスタンスの数に頼る今のテストとプログラム（`tests/programs/` の `.pto`）
- Test: `tests/programs/one_type_per_def.pto`（`# expect: python`）

**Interfaces:**
- Consumes: Task 6 の `elem_default_round`・`Rule::Method`・`calls_user`（R13）。
- Produces:
  - `DefInfo` に、引数ごとの型と戻り値の型を持たせる（`collect_defs` で作る。型注釈があればその型、なければ新しい型変数）。既定値の定数の型は、渡されたかどうかにかかわらず、引数の型と単一化する（`def f(a, k=0)` の k は int）。
  - def の本体は1回だけ、def 文の位置（`def_stmt`）で、その def の slot で検査する。引数の変数を引数の型と単一化する。
  - 呼び出しは、今と同じく位置引数・名前つき引数・既定値の順に埋め、埋めた型を def の引数の型と1つずつ単一化する。合わなければ `mismatch`（主ラベルは呼び出しの引数、副ラベルは引数の型が決まった場所）。式の型は def の戻り値の型。保留しない（`Rule::UserCall` を消す）。
  - 使う関数：モジュール直下のコードから、`Ref::Func` の参照（呼び出し。Task 11 からは値としての参照も）をたどって届く def。def の本体ごとに参照を集め、幅優先でたどる。使う関数の slot は `report_unresolved` が true。使わない関数の slot は false で、診断は出すが「型が決まりません」は出さず、C++ も作らない（計画1の呼ばれない関数と同じ扱い）。`fall_off_end` の型変数の例外（R16）は、使わない関数の slot でだけ残す。
  - `solve(None)` は `solve_round` → `default_round` → `elem_default_round`。どれかが進めば初めから解き直す。
  - `checked.rs`：`Checked::instances: Vec<Instance>` を `Checked::functions: Vec<Function>`（def 文の順。使う関数だけ）に、`OpImpl::Call { instance }` を `OpImpl::Call { func: usize }`（`functions` の番号）にする。`Function { def, params, ret, body }`。
  - 生成：使う def ごとに C++ の関数を1つ作る。名前は今の `func_name(name, index)` のまま（index は `functions` の番号）。
  - 消すもの：`force_round`（strict と any）、`fitting_instance`・`fits`・`in_call_chain`・`has_open_instance`・`signatures`、`MAX_INSTANCES`・`MAX_RAW_INSTANCES`・`MAX_KEY_SIZE`・`MAX_DEPTH`（本体を入れ子で検査しなくなる）、`merge_instances`・`renumber_calls`、インスタンスの本体の診断に添えた呼び出しの副ラベル（`call_labels`・`add_call_labels`・`msg::call_site`）、`check_uncalled`。使わなくなる文言も `msg.rs` から消す。

- [ ] **Step 1: 失敗するテストを書く**

```rust
// 作者の決定：関数ごとに型を1つに決める（設計書の「型」の例）
assert_eq!(errs("def first(a):\n    return a[0]\nx = first([1])\ny = first([\"a\"])\n"), vec!["型が合いません：int と str"]);
assert_eq!(types("def first(a):\n    return a[0]\nx = first([1])\ny = first([2])\n"), "x: int\ny: int");
assert_eq!(errs("def f(a, k=0):\n    return a + k\nf(1, \"x\")\n"), vec!["型が合いません：int と str"]);
// 型の決まらない呼び出しを後回しにしていた例も、その場で決まる
assert_eq!(types("x = []\ndef add(a):\n    a.append(1)\nadd(x)\n"), "x: list[int]");
let rec = "def f(a, n):\n    a.append(1)\n    if n > 0:\n        f([], n - 1)\n    return\nf([5], 3)\n";
assert!(errs(rec).is_empty());
let never = "def f(a, n):\n    if n > 0:\n        f([], n - 1)\n    return\nf([], 3)\n"; // 要素は int（判断4）
assert!(errs(never).is_empty());
// Task 6 の既知の限界だった形も通る（Python も通る）
assert!(errs("def f(n):\n    return n + 1.5\nx = []\nfor v in x:\n    print(f(v + v))\n").is_empty());
// 使わない関数は、型が決まらなくても誤りにせず、C++ も作らない
assert!(errs("def g(a):\n    return a\n").is_empty());
assert!(errs("def g(a):\n    return h(a)\ndef h(b):\n    return b\n").is_empty());
```

`first` の誤りの副ラベルが、先に型を決めた `first([1])` の `[1]` を指すことも、計画1の副ラベルのテストと同じ書き方で確かめる。生成のテスト：使わない def の C++ の関数がないこと。相互再帰の2つの def が、それぞれ1つずつの C++ の関数になること。

`tests/programs/one_type_per_def.pto`（`# expect: python`）：新しい `[]` を渡して再帰するバックトラック（`build([], n - 1, out)`）、`x = []` を関数で埋める、相互再帰、同じ型で何か所からも呼ぶ関数、既定値つきの引数。

今のテストのうち、1つの def を違う型で呼ぶもの（Task 5 の `first` の例など）は、誤りになることを確かめるテストに書き換えるか、同じ型で呼ぶように直す。インスタンスの数を数えるテストは、`functions` の数（使う def の数）を数えるように直す。`list_undecided_calls.pto` のうち、違う型で呼ぶ形（u1 の形と `main()` の版）は、同じ型の形に直す。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`、clippy、fmt、リストのプログラムを ASan/UBSan で
- [ ] **Step 5: コミット** — `refactor: 関数ごとに型を1つに決める`

---

### Task 7: 辞書と集合

**Files:**
- Modify: `src/sema/infer/{container,method,mod,iter}.rs`（`iter.rs` はここで作る）、`src/sema/builtins.rs`、`src/sema/resolve.rs`（組み込みの名前）、`src/sema/checked.rs`、`src/codegen/{container,iter}.rs`、`src/msg.rs`
- Test: `tests/programs/{dict_basic,set_basic}.pto`、`tests/programs/{err_dict_key,err_dict_iter,err_set_iter}.pto`

**Interfaces:**
- Consumes: Task 4 の `Dict`・`Set`、Task 6 の `Rule::Method`。
- Produces:
  - `OpImpl::DictIndex`、`OpImpl::SetOp(SetOp)`（`enum SetOp { Or, And, Sub, Xor }`。二項の式の id。`|=` などは文の id に同じ値を入れ、その場で変える）、`CmpImpl::Unordered`（辞書と集合の `==`・`!=`。ほかの比較は `op_types`）。`CmpImpl::In` は辞書のキーと集合にも使う。
  - `enum DictMethod { Get, Keys, Values, Items, Pop, Setdefault, Clear, Copy }`、`enum SetMethod { Add, Remove, Discard, Clear, Copy }`。`keys`・`values`・`items` は `Iterator[K]`・`Iterator[V]`・`Iterator[tuple[K, V]]` を返す。`k in d.keys()` は `k in d` と同じに生成する。`get` は既定値がなければ `unsupported("既定値のない get")`。
  - `Rule::Hashable`（引数は型1つ。決まったら int・str・bool と、それらのタプル・可変長タプルかを見る。違えば `unhashable`）。辞書のキーと集合の要素の型すべてに付ける。
  - `Builtin::Set`・`Builtin::Dict` と `BuiltinCall::Set`・`BuiltinCall::Dict`。この Task では引数なし（`set()`・`dict()`）。`{}` は辞書。空のリテラルの要素は `empty_elems` に入れる。
  - `infer/iter.rs`：`consumed: HashSet<NodeId>`、`fn consume(&mut self, e: &Expr)`、`fn check_iter_positions(&mut self)`。型が `Iterator` の式のうち、`consume` していないものに `iter_value` を出す（型がすべて決まった後、`into_checked` の前）。`for` の対象、`in` の右辺、`print(*x)`、分解の右辺、繰り返しを受け取る関数の引数を `consume` する。
  - `each`：型が `Iterator` の式は、ランタイムの繰り返し（`next(out)`）を回すループにする。辞書と集合は `pt::iter` を回す。

- [ ] **Step 1: 失敗するテストを書く**

```rust
assert_eq!(
    types("d = {}\nd[\"a\"] = 1\ns = set()\ns.add((1, 2))\ne = {1: [2]}\nf = {1, 2}\n"),
    "d: dict[str, int]\ns: set[tuple[int, int]]\ne: dict[int, list[int]]\nf: set[int]"
);
assert_eq!(errs("d = {[1]: 2}\n"), vec!["list[int] は辞書のキーや集合の要素にできません"]);
assert_eq!(errs("s = {1.5}\n"), vec!["float は辞書のキーや集合の要素にできません"]);
assert_eq!(errs("d = {1: 2}\nx = d.items()\n"), vec!["items の値は、for や sum などにそのまま渡してください"]);
assert_eq!(errs("d = {1: 2}\nprint(d.get(1))\n"), vec!["既定値のない get にはまだ対応していません"]);
assert_eq!(errs("b = {1} < {2}\n")[0], "< は set[int] と set[int] の組み合わせに使えません");
```

`tests/programs/dict_basic.pto`（`# expect: python`）：リテラル、読み書き、`in`、`del`、`len`、`get(k, d)`、`keys`・`values`・`items` の `for`（タプルの左辺）、`pop` と既定値つきの `pop`、`setdefault` の戻り値、`if k in d: d[k] += 1 else: d[k] = 1` の数え上げ、`print(d)`、値がリストの辞書と `d[k].append`、上書きで順が変わらないこと、消して入れ直すと最後に回ること、タプルのキー、順の違う辞書の `==`、`k in d.keys()`、`print(*d)`。

`tests/programs/set_basic.pto` と `.out`（集合の順は判断6による）：

```python
s = {3, 1}
s.add(2)
s.add(1)
print(s, len(s), 2 in s)
s.discard(3)
s.remove(1)
print(s)
t = {5, 2, 7}
print(s | t, t & {7, 5}, t - {2}, t ^ {7, 9})
u = set()
u |= {4}
print(u, set() == set(), {1, 2} == {2, 1})
for x in t:
    print(x)
```

```
{3, 1, 2} 3 True
{2}
{2, 5, 7} {5, 7} {5, 7} {5, 2, 9}
{4} True True
5
2
7
```

実行時エラー（`.err`）：
- `err_dict_key.pto`：`d = {"a": 1}`、`print(d["b"])` → `err_dict_key.pto:2: 実行時エラー: 辞書にないキーです：'b'`
- `err_dict_iter.pto`：`d = {1: 2}`、`for k in d:`、`    d[k + 1] = 0` → `err_dict_iter.pto:2: 実行時エラー: 繰り返しの途中で辞書のキーを足したり消したりしました`
- `err_set_iter.pto`：`s = {1}`、`for x in s:`、`    s.discard(x)` → `err_set_iter.pto:2: 実行時エラー: 繰り返しの途中で集合の要素を足したり消したりしました`

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer` と `cargo test --test programs -- dict_ set_basic err_dict err_set`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: 辞書と集合を型検査して C++ にする`

---

### Task 8: 繰り返しを作る関数と受け取る関数

**Files:**
- Create: `runtime/iter.hpp`
- Modify: `src/sema/builtins.rs`、`src/sema/resolve.rs`、`src/sema/infer/iter.rs`、`src/sema/checked.rs`、`src/codegen/iter.rs`、`runtime/potto.hpp`、`src/driver.rs`、`runtime/tests/containers_test.cpp`、`src/msg.rs`
- Test: `tests/programs/iter_builtins.pto`、`tests/programs/{err_min_empty,err_unpack_iter}.pto`

**Interfaces:**
- Consumes: Task 7 の `consume`・`each`。
- Produces:
  - `Builtin` に `List, Tuple, Sorted, Sum, Any, All, Enumerate, Zip, Reversed` を足す。`Set`・`Dict` は繰り返し1つも受け取る（`dict` は2要素のタプルの繰り返し）。`range` は `for` の外では `Iterator[int]`。`min`・`max` は、繰り返し1つ、または2つ以上の同じ型の値（int と float を混ぜるときは計画1の `mixed_minmax`）を受け取る。並べられる型は int・float・bool・str と、それらのタプル・リスト・可変長タプル。
  - `BuiltinCall` に `List, Tuple, Set, Dict, Sorted, Sum, MinIter, MaxIter, Any, All, Enumerate, Zip, Reversed, ReversedRange, Range` を足す（引数のない `set()`・`dict()` も `Set`・`Dict`）。`tuple(x)` は `tuple[T, ...]`。`enumerate(x, start)` の `start` は位置でも `start=` でもよい。`zip` は1つ以上。`reversed` は、リスト・文字列・可変長タプルと、引数に直接書いた `range(...)`（`ReversedRange`）。`sum` は int・float・bool の要素（bool は int として足す）。
  - ランタイム（`runtime/iter.hpp`）：

```cpp
template <class S, class F> void for_each(S&& src, F&& f);   // f が false を返したら止める。Task 12 で押す繰り返しも受ける
auto range_iter(i64 start, i64 stop, i64 step);  auto reversed_range(i64 start, i64 stop, i64 step);
auto enumerate_iter(It it, i64 start);  auto zip_iter(It... its);  auto reversed(const List<T>&);  // Str・VTuple も
List<T> to_list(S&&);  VTuple<T> to_vtuple(S&&);  Set<T> to_set(S&&);  Dict<K, V> to_dict(S&&);
List<T> sorted(S&&, bool reverse);  i64 sum_int(S&&);  f64 sum_float(S&&);  bool any(S&&);  bool all(S&&);
T min_of(S&&);  T max_of(S&&);                               // 空なら実行時エラー。同じ値なら最初のもの
std::array<T, N> unpack_iter(It&&);                           // 数が違えば実行時エラー（余りも数える）
```

  - `reversed(list)` は、Python と同じく、毎回いまの長さを見ながら後ろから読む。`sorted` は `std::stable_sort` で、`reverse` は比べ方を逆にする（同じ値の順を保つ）。`sum_int` は run で桁あふれを検査する。
  - `in` の右辺が `Iterator` なら、先頭から探して見つかったら止める。
  - `print(*x)`・分解・`a.extend(x)`・`a += x` は、すべての繰り返しを受け取る。

- [ ] **Step 1: 失敗するテストを書く**

```rust
assert_eq!(
    types("a = [3, 1]\nb = sorted(a)\nc = list(range(3))\nd = tuple(a)\ne = sum(a)\nf = max(\"b\", \"ab\")\n"),
    "a: list[int]\nb: list[int]\nc: list[int]\nd: tuple[int, ...]\ne: int\nf: str"
);
assert_eq!(
    types("p = list(enumerate(\"ab\"))\nq = list(zip([1], [\"x\"]))\nr = dict(zip(\"ab\", [1, 2]))\n"),
    "p: list[tuple[int, str]]\nq: list[tuple[int, str]]\nr: dict[str, int]"
);
assert_eq!(errs("r = range(3)\n"), vec!["range の値は、for や sum などにそのまま渡してください"]);
assert_eq!(errs("a = [1]\nprint(zip(a, a))\n"), vec!["zip の値は、for や sum などにそのまま渡してください"]);
assert_eq!(errs("print(sum([\"a\"]))\n"), vec!["sum は list[str] に使えません"]);
```

`containers_test.cpp`：`range_iter(5, -1, -2)` が 5 3 1、`reversed_range(0, 5, 2)` が 4 2 0、`to_str(sorted(pt::iter(pt::List<f64>{0.0, -0.0, 0.0}), true)) == "[0.0, -0.0, 0.0]"`（等しい値の順を保つ。Python の `sorted([0.0, -0.0, 0.0], reverse=True)` と同じ）。

`tests/programs/iter_builtins.pto`（`# expect: python`）：`list`・`tuple`・`set`（`len` と `sorted` で表示）・`dict(zip(...))`、`sorted(..., reverse=True)`、`sum`・`min`・`max`・`any`・`all` をリスト・文字列・`range`・辞書に、`enumerate` と `start=1`、`zip` の3つと長さの違い、`reversed` をリスト・文字列・`range(...)` に、`for i, (x, y) in enumerate(zip(a, b)):`、`x, y = reversed([1, 2])`、`print(*range(5))`、`print(*enumerate("ab"))`、`3 in range(5)`、`a.extend(range(3))`、`min([(2, 1), (1, 5)])`、`max("b", "ab")`。

実行時エラー：
- `err_min_empty.pto`：`print(min([]))` → `err_min_empty.pto:1: 実行時エラー: min に空の並びを渡しました`
- `err_unpack_iter.pto`：`x, y = range(3)` → `err_unpack_iter.pto:1: 実行時エラー: 値の数が合いません（2 個のところに 3 個）`

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer`、`cargo test --test runtime`、`cargo test --test programs -- iter_builtins err_min err_unpack_iter`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: list や sorted など繰り返しを扱う組み込み関数を入れる`

---

### Task 9: スライス

**Files:**
- Modify: `src/sema/infer/container.rs`、`src/sema/infer/mod.rs`（`Rule::Slice`）、`src/sema/checked.rs`、`src/codegen/container.rs`、`runtime/core.hpp`、`runtime/list.hpp`、`runtime/str.hpp`、`runtime/tests/containers_test.cpp`
- Test: `tests/programs/slices.pto`、`tests/programs/err_slice_step.pto`

**Interfaces:**
- Produces:
  - `Rule::Slice`（引数は対象と、書いた端の型）、`OpImpl::Slice`（添字の式の id）。対象はリスト・文字列・可変長タプルで、結果は同じ型の新しい値。端は int か bool。決まった長さのタプルのスライスは `unsupported("この添字")`。スライスへの代入は `unsupported("スライスへの代入")`、`del a[l:r]` は `unsupported("この del")`。
  - ランタイム：`struct SliceRange { i64 start, step, count; }; SliceRange slice_range(i64 len, std::optional<i64> lo, std::optional<i64> hi, std::optional<i64> step);`（CPython の `PySlice_AdjustIndices` と同じ。step が 0 なら build でも止める）。`List::slice`・`str_slice`・`VTuple::slice` はこれを使う。

- [ ] **Step 1: 失敗するテストを書く**

```rust
assert_eq!(
    types("a = [1, 2]\nb = a[::-1]\ns = \"abc\"[1:]\nt = tuple(a)[:1]\n"),
    "a: list[int]\nb: list[int]\ns: str\nt: tuple[int, ...]"
);
assert_eq!(errs("a = [1]\na[0:1] = [2]\n"), vec!["スライスへの代入にはまだ対応していません"]);
```

`containers_test.cpp`：`slice_range(5, {}, {}, -1)` が `{4, -1, 5}`、`slice_range(5, -100, 100, 2)` が `{0, 2, 3}`、`slice_range(3, 5, 1, -1)` が `{2, -1, 1}`（Python の `range(3)[5:1:-1]` で確かめる）。

`tests/programs/slices.pto`（`# expect: python`）：長さ 0〜4 のリストと文字列について、`lo`・`hi` を -6〜6、step を -3・-2・-1・1・2・3 で回す3重ループの結果と、端や step を省いた形（`a[:k]`、`a[k:]`、`a[::k]`、`a[:]`、`a[::-1]`、`s[::-1]`）を並べて出す。`b = a[:]; b[0] = 9; print(a)` で複製を確かめる。

`err_slice_step.pto`：`a = [1]`、`k = 0`、`print(a[::k])` → `err_slice_step.pto:3: 実行時エラー: スライスの step に 0 は使えません`

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer`、`cargo test --test runtime`、`cargo test --test programs -- slices err_slice`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: リストと文字列のスライスを入れる`

---

### Task 10: 文字列のメソッドと bin

**Files:**
- Modify: `src/sema/infer/method.rs`、`src/sema/builtins.rs`、`src/sema/resolve.rs`、`src/sema/checked.rs`、`src/codegen/container.rs`、`runtime/str.hpp`、`runtime/core.hpp`、`runtime/tests/containers_test.cpp`
- Test: `tests/programs/str_methods.pto`、`tests/programs/err_str_index.pto`

**Interfaces:**
- Produces:
  - `enum StrMethod { Split, Strip, Lstrip, Rstrip, Join, Count, Find, Rfind, Index, Replace, Startswith, Endswith, Upper, Lower, Isdigit, Isalpha, Isupper, Islower, Zfill, Ljust, Rjust, Center }`。引数は Python と同じ（`split(sep)`、`strip(chars)`、`replace(old, new, count)`、`ljust(width, fillchar)` などの省略できる引数を含む）。`join` は str の繰り返しを受け取る（`consume` する）。`startswith`・`endswith` の引数は str だけ。
  - `Builtin::Bin`・`BuiltinCall::Bin`（`bin(10)` は `'0b1010'`、`bin(-5)` は `'-0b101'`）。
  - ランタイム：`pt::str_split(const Str&)`、`pt::str_split(const Str&, const Str& sep)`、`pt::str_join(const Str& sep, S&& src)` のように、`pt::str_<メソッド名>` の関数にする。`pt::bin(i64)`。
  - 空白は Python の `str.split()` と同じく、ASCII の空白・`\t`・`\n`・`\v`・`\f`・`\r`・`\x1c`〜`\x1f`。大文字・小文字・数字・英字は ASCII だけ（判断12）。

- [ ] **Step 1: 失敗するテストを書く**

```rust
assert_eq!(
    types("s = \"a b\"\nw = s.split()\nn = s.count(\"o\")\nj = \",\".join(w)\nb = bin(5)\n"),
    "s: str\nw: list[str]\nn: int\nj: str\nb: str"
);
assert_eq!(errs("x = \",\".join([1])\n"), vec!["型が合いません：str と int"]);
```

`tests/programs/str_methods.pto`（`# expect: python`）：`"  a  b ".split()`、`"a,,b".split(",")`、`"".split()`、`"xxaxx".strip("x")`、`find`・`rfind` の見つからない場合、`"aaaa".count("aa")`、`"ab".count("")`、`replace` の回数つきと空の `old`、`"-42".zfill(5)`、`ljust`・`rjust`・`center` の詰め文字つき（`"ab".center(5, "*")` を含む）、`"".isdigit()`、`"A1".isupper()`、`upper`・`lower`、`" ".join(...)` にリスト・`sorted(s)`・`reversed(s)`・`range` を `str` にしたもの（Task 11 までは `[str(i) for i in ...]` を使わず、リテラルのリストで）、`list(s)`、`bin(10)`・`bin(-5)`・`bin(0)`、`"hello".count("o")`（作者が試した書き方）。

`err_str_index.pto`：`print("abc".index("d"))` → `err_str_index.pto:1: 実行時エラー: 文字列の中に 'd' がありません`

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer` と `cargo test --test programs -- str_methods err_str_index`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: 文字列のメソッドと bin を入れる`

---

### Task 11: 無名関数と関数の値

**Files:**
- Create: `src/sema/infer/value.rs`、`src/codegen/value.rs`
- Modify: `src/sema/infer/{mod,expr,iter,method}.rs`、`src/sema/builtins.rs`、`src/sema/resolve.rs`、`src/sema/checked.rs`、`src/codegen/{expr,iter,mod}.rs`、`runtime/iter.hpp`、`runtime/tests/containers_test.cpp`、`src/msg.rs`
- Test: `tests/programs/{sort_key,func_values}.pto`（`.out`）、`tests/programs/python_input.pto`（`# expect: python` と `.in`）

**Interfaces:**
- Consumes: Task 8 の `for_each` と受け取る関数。
- Produces:
  - 無名関数 `x => e` の型は `Func`。引数は新しい型変数で、本体はそのコードの中で検査する（型は1つ。判断3）。引数は `VarKind::Param`、持ち主は無名関数を書いたコードの持ち主にする（`Global` にしない）。
  - 値として使う名前：
    - def の名前は、その def の型（Task 6B の引数の型と戻り値の型）の `Func`。`OpImpl::FuncRef { func: usize }`（`Checked::functions` の番号）を名前の式の id に入れる。値として参照した def も、Task 6B の「使う関数」に数える。
    - 組み込み関数の名前は、`int`・`float`・`str`・`bool`・`len`・`abs`・`ord`・`chr`・`sum`・`sorted`・`list`・`tuple`・`set`・`min`・`max` だけ。`Rule::BuiltinRef(Builtin)` が、1引数の呼び出しと同じ規則で戻り値の型を決める。`OpImpl::BuiltinRef(BuiltinCall)`。ほかの組み込み関数は `unsupported("この関数を値として使うこと")`、`str.lower` などは `unsupported("メソッドを値として使うこと")`。
  - `Func` の型の変数の呼び出しは、変数の型を `Func(引数の型, 新しい型変数)` と単一化する。`OpImpl::CallValue`（呼び出しの式の id）。名前つき引数は `unknown_kw`。
  - `Builtin::{Map, Filter}`・`BuiltinCall::{Map, Filter}`。`map` は繰り返し1つ以上を受け取る。`sort`・`sorted`・`min`・`max` は `key=`（`(T) => K`。K は並べられる型）と、`sort`・`sorted` は `reverse=` も受け取る。
  - `fn check_func_values(&mut self)`（型がすべて決まった後）：`Func` の型が、リスト・辞書・集合・タプル・可変長タプル・`Iterator` の要素、`Func` の戻り値、def の戻り値、`Global` の変数のどこかにあれば `func_escape`。`Func` の型の変数（引数を含む）への代入が2か所以上あっても `func_escape`（引数は呼び出しで入るので、本体での代入が1つでもあれば）。
  - 生成：無名関数は `[&](P1 v_a) -> R { return ...; }`。`Func` の型の変数と引数は `std::function`。組み込み関数と def の名前は、それを呼ぶラムダにする。関数の値を通した呼び出しは、利用者の関数の呼び出しとして扱う（`calls_user` が true）。
  - ランタイム：`map_iter(f, its...)`、`filter_iter(f, it)`、`sort_by(const List<T>&, F key, bool reverse)`、`sorted_by(S&&, F key, bool reverse)`、`min_by(S&&, F key)`、`max_by(S&&, F key)`。`key` は要素ごとに先頭から1回ずつ呼んでから、`std::stable_sort` で並べる。`min_by`・`max_by` は同じ値なら最初のもの。

- [ ] **Step 1: 失敗するテストを書く**

```rust
has_types("f = x => x * 2\ny = f(3)\n", &["f: (int) => int", "y: int"]);
has_types(
    "a = [\"bb\", \"a\"]\nb = sorted(a, key=len)\nc = list(map(int, a))\nd = list(filter(x => x != \"a\", a))\n",
    &["a: list[str]", "b: list[str]", "c: list[int]", "d: list[str]"],
);
assert_eq!(types("def sq(x):\n    return x * x\nb = list(map(sq, [1, 2]))\n"), "b: list[int]");
assert_eq!(errs("fs = [x => x]\n"), vec!["関数の値をここには入れられません"]);
assert_eq!(errs("def g():\n    return x => x\ng()\n"), vec!["関数の値をここには入れられません"]);
assert_eq!(errs("f = x => x\nf = x => x + 1\n"), vec!["関数の値をここには入れられません"]);
assert_eq!(errs("m = map(int, [\"1\"])\n"), vec!["map の値は、for や sum などにそのまま渡してください"]);
assert_eq!(errs("b = sorted([\"a\"], key=str.lower)\n"), vec!["メソッドを値として使うことにはまだ対応していません"]);
assert_eq!(errs("for x in map(print, [1]):\n    pass\n"), vec!["この関数を値として使うことにはまだ対応していません"]);
```

`containers_test.cpp`：`sort_by` で、`key` の呼び出しの順と回数を数える（要素が5つなら5回、先頭から）。

`tests/programs/sort_key.pto` と `.out`（`.out` は `=>` を `lambda` に直した Python で作る）：同じキーの要素がある `sorted(a, key=x => x[0])` と `reverse=True`、`key` に `print` する def を渡して呼ぶ順を出す、タプルのリストとリストのリストの `sort()`、`sorted(s, key=...)`、`min`・`max` の `key=` で同じ値が複数ある場合、`a.sort(key=..., reverse=True)`、`min(a, b, key=abs)`。

`tests/programs/func_values.pto` と `.out`：変数を取り込む無名関数、`def apply(f, x): return f(x)` に、同じ型 `(int) => int` の無名関数と def の名前を渡す（関数ごとに型は1つなので、`len` は別の `def apply_len(f, a): return f(a)` に渡す）、`(x => x + 1)(2)`、引数2つの無名関数、`map` に繰り返し2つ、`filter`、関数の中で引数の関数を呼ぶ再帰。

`tests/programs/python_input.pto`（`# expect: python`）と `.in`：

```python
n, m = map(int, input().split())
a = list(map(int, input().split()))
x, y = input().split()
print(n + m, x + y)
print(" ".join(map(str, a)))
print(*a)
print(sum(a), max(a), min(a), sorted(a, reverse=True))
```

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer`、`cargo test --test runtime`、`cargo test --test programs -- sort_key func_values python_input`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: 無名関数と関数の値、map・filter・key= を入れる`

---

### Task 12: 内包表記とジェネレータ式

**Files:**
- Modify: `src/sema/infer/iter.rs`、`src/sema/resolve.rs`（内包表記の変数の種類の見直し）、`src/codegen/iter.rs`、`runtime/iter.hpp`
- Test: `tests/programs/comprehensions.pto`

**Interfaces:**
- Consumes: Task 8 の受け取る関数、Task 7 の `consume`。
- Produces:
  - リスト・集合・辞書の内包表記は、`for` 節と `if` 節をいくつでも持てる。変数は内包表記の中だけで見え、`VarKind::Local`・持ち主は書いたコードの持ち主にする（`Global` にしない）。生成は `({ ... })` の中のループで、変数はループの中で宣言する。
  - ジェネレータ式の型は `Iterator[T]`。書けるのは、繰り返しを受け取る組み込み関数（`list`・`tuple`・`set`・`dict`・`sorted`・`sum`・`min`・`max`・`any`・`all`）と `str.join`・`list.extend` の引数だけ。`for` の対象、`map`・`filter`・`zip`・`enumerate`・`reversed` の引数、`print(*...)`、分解の右辺に書くと `unsupported("ここでのジェネレータ式")`。変数に入れると `iter_value("ジェネレータ式")`。
  - ランタイム：`template <class T, class Fn> auto gen(Fn fn)`。`fn(yield)` が要素ごとに `yield(x)` を呼び、`yield` が false を返したら止める。`for_each` は `gen` も受け取る。`any`・`all`・`min`・`max` は、結果が決まったら止める（Python と同じく、残りの要素を作らない）。

- [ ] **Step 1: 失敗するテストを書く**

```rust
has_types(
    "a = [x * 2 for x in range(3) if x]\nb = {x: str(x) for x in a}\nc = {ch for ch in \"aba\"}\nd = sum(x for x in a)\ne = [[0] * 2 for _ in range(3)]\nf = sum(x > 1 for x in a)\n",
    &["a: list[int]", "b: dict[int, str]", "c: set[str]", "d: int", "e: list[list[int]]", "f: int"],
);
assert_eq!(errs("for x in (y for y in [1]):\n    pass\n"), vec!["ここでのジェネレータ式にはまだ対応していません"]);
assert_eq!(errs("a = [x for x in [1]]\nprint(x)\n"), vec!["x は定義されていません"]);
```

`tests/programs/comprehensions.pto`（`# expect: python`）：`for` 節2つと `if` 節2つ、外の変数を使う内包表記、`g = [[0] * m for _ in range(n)]; g[0][0] = 1`（ほかの行は変わらない）、辞書と集合の内包表記（集合は `sorted` して出す）、`sum`・`any`・`all`・`min`・`max`・`sorted`・`"".join` にジェネレータ式、`any(chk(x) for x in [1, 2, 3])` で `chk` が `print` する（`chk 1`・`chk 2` だけが出る）、`sum(x > 0 for x in a)`（設計書の例）、内包表記の入れ子 `[[i * j for j in range(3)] for i in range(3)]`、def の中の内包表記、`[int(x) for x in "1 2".split()]`。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer` と `cargo test --test programs -- comprehensions`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: 内包表記とジェネレータ式を入れる`

---

### Task 13: f 文字列の書式

**Files:**
- Create: `src/sema/format.rs`、`runtime/format.hpp`
- Modify: `src/sema/mod.rs`、`src/sema/infer/{mod,expr}.rs`、`src/codegen/expr.rs`、`runtime/potto.hpp`、`src/driver.rs`、`runtime/tests/containers_test.cpp`、`src/msg.rs`
- Test: `tests/programs/fstring_format.pto`

**Interfaces:**
- Produces:

```rust
pub struct FormatSpec {
    pub fill: char, pub align: Option<char>, pub sign: Option<char>, pub alt: bool, pub zero: bool,
    pub width: Option<u32>, pub grouping: Option<char>, pub precision: Option<u32>, pub kind: Option<char>,
}
/// Python の書式指定の文法で読む。読めなければ None。
pub fn parse_format_spec(spec: &str) -> Option<FormatSpec>;
/// zonk した型 t に使えるか（判断11）。
pub fn spec_fits(spec: &FormatSpec, t: &Type) -> bool;
```

  - 型検査：書式のある部分は `Rule::Format(String)`（引数は式の型）で、型が決まったら `spec_fits` を見る。読めないか合わなければ `bad_format_spec`。書式のない部分は `str(x)` と同じで、どの型でもよい。
  - 生成：書式を `parse_format_spec` で読み直し、`pt::format(x, pt::Spec{...})` にする。
  - 型ごとに使えるもの：int は型なし・`d b o x X` と `e E f F g G %`（float に直す）、float は `e E f F g G %` と、精度のない型なし、str は型なしか `s` で、符号・`#`・`0`・`,`・`_` なし。`=` の整列は数だけ。bool は空の書式だけ。
  - ランタイム：`struct Spec { char fill, align, sign; bool alt, zero; i64 width; char grouping; i64 precision; char type; };`（ないものは 0 か -1）と、`Str format(i64, const Spec&)`、`Str format(f64, const Spec&)`、`Str format(const Str&, const Spec&)`。浮動小数の桁は `std::to_chars` で作る（Python と同じく、正確な2進の値を偶数丸めする）。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/format.rs`：

```rust
let s = parse_format_spec("*^+#010,.3f").unwrap();
assert_eq!((s.fill, s.align, s.sign, s.alt, s.zero), ('*', Some('^'), Some('+'), true, true));
assert_eq!((s.width, s.grouping, s.precision, s.kind), (Some(10), Some(','), Some(3), Some('f')));
assert_eq!(parse_format_spec(">10").unwrap().width, Some(10));
assert!(parse_format_spec("abc").is_none() && parse_format_spec("10.2q").is_none());
let p = |x| parse_format_spec(x).unwrap();
assert!(!spec_fits(&p("d"), &Type::Float) && spec_fits(&p("f"), &Type::Int));
assert!(!spec_fits(&p(".3"), &Type::Float) && spec_fits(&p(">8"), &Type::Float));
assert!(!spec_fits(&p(">5"), &Type::Bool) && !spec_fits(&p("+"), &Type::Str));
```

```rust
assert_eq!(errs("x = 1.5\nprint(f\"{x:d}\")\n"), vec!["書式 \"d\" は float に使えません"]);
```

`tests/programs/fstring_format.pto`（`# expect: python`）：int の幅・詰め文字・整列・符号・`0`・`,`・`_`・`b o x X` と `#`、float の `.Nf`（`0.125:.2f`、`2.675:.2f` のような偶数丸めの例）・`e`・`g`・`%`・符号・幅・`{1234567.891:,.2f}`・`-0.0:.1f`・`.20f`・`nan` と `inf` の `f`、str の幅・整列・精度、`f"{a}"` にリスト・辞書・タプル、`f"{x}" "y"` の並置。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib format infer` と `cargo test --test programs -- fstring_format`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: f 文字列の書式指定を入れる`

---

### Task 14: input: の配列とタプル

**Files:**
- Modify: `src/sema/infer/stmt.rs`、`src/codegen/stmt.rs`（`input`）、`runtime/io.hpp`
- Test: `tests/programs/input_arrays.pto`（`.in`・`.out`）

**Interfaces:**
- Produces: `InputType::Array(T, n)` は `list[T]`、`InputType::Tuple` はタプル。`n` は int の式で、同じ `input:` の上の行の変数と外の変数を使える。`n` は外側の配列から順に1回ずつ評価し、負なら空のリストにする（Python で `range(n)` を回したときと同じ）。要素は上から順に、空白と改行で区切ったトークンを読む。

- [ ] **Step 1: 失敗するテストを書く**

```rust
assert_eq!(
    types("input:\n  n: int\n  a: [int; n]\n  g: [[int1; 2]; n]\n  e: [(int1, str); n]\n  p: (int, float)\n"),
    "n: int\na: list[int]\ng: list[list[int]]\ne: list[tuple[int, str]]\np: tuple[int, float]"
);
assert_eq!(errs("input:\n  a: [int; \"x\"]\n"), vec!["型が合いません：int と str"]);
```

`tests/programs/input_arrays.pto` と `.in`・`.out`（`.out` は、同じ入力を読む Python で作る）：`h, w: int` の後の `s: [str; h]`（盤面）、`edges: [(int1, int1); m]`、`[[int; w]; h]`、`p: (int, str)`、外の変数を数にした配列、数が 0 の配列、ループの中の `input:` で配列を読む。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib infer` と `cargo test --test programs -- input_arrays`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: input: で配列とタプルを読めるようにする`

---

### Task 15: 入れ子の def と nonlocal

**Files:**
- Create: `src/sema/infer/nested.rs`
- Modify: `src/sema/resolve.rs`、`src/sema/infer/{mod,func,stmt,value}.rs`、`src/sema/checked.rs`、`src/codegen/{mod,expr,stmt,value}.rs`、`src/msg.rs`
- Test: `tests/programs/{nested_def,nested_deep}.pto`、`tests/errors/{nonlocal_unbound,nested_forward_call,nested_local_before_assign}.pto`

**Interfaces:**
- Consumes: Task 11 の `Func` と生成。
- Produces:
  - 名前解決：def の中の def を受け付ける（モジュール直下の if や for の中の def は計画1のまま）。入れ子の def の引数と変数は、持ち主を入れ子の def にする。`nonlocal x` は外側の関数の `x` を指す（なければ `nonlocal_unbound`）。代入した名前の規則は Python と同じで、書かずに外側の関数の変数を `+=` で書き換えると `local_before_assign` に nonlocal のヒントを付ける。
  - 型推論：入れ子の def は、def 文に来たときに、外側のコードの中で本体を検査する（型は1つ。判断3）。`checked.rs` の `Body` に `pub nested: HashMap<NodeId, (Vec<Type>, Type)>`（入れ子の def 文の id → 引数の型と戻り値の型）を足す。呼び出しは `OpImpl::NestedCall { def: NodeId }`。既定値は計画1と同じく呼び出しの位置で埋める。後で定義する入れ子の def の呼び出しは `unsupported("後で定義する入れ子の def の呼び出し")`。名前を値として使えば `Func` になる（Task 11 の規則に従う）。
  - 生成：入れ子の def は、def 文の位置に `auto n_<名前>_<id> = [&](this auto&& self, T1 v_a, ...) -> R { ... };`。本体の中の自分の呼び出しは `self(...)`。入れ子の def が使う外側の関数の変数は、外側の関数の本体の先頭で宣言し、もとの代入は宣言なしの代入にする。
  - 評価の順：入れ子の def が使う変数は、`is_simple`・`seq`・文字列の追記（`self_append`・`append`）でモジュールの変数と同じに扱う。入れ子の def の呼び出しは `calls_user` を true にする。

- [ ] **Step 1: 失敗するテストを書く**

`tests/errors/`（`.err` の1行目の文言）：
- `nonlocal_unbound.pto`：`def f():` の中の `def g():` に `nonlocal x` と `x = 1`、`g()`、`f()` → `x は外側の関数の変数ではありません`
- `nested_forward_call.pto`：`def f():` の中で、`def a(): return b()` を `def b(): return 1` より前に書いて `a()` を呼ぶ → `後で定義する入れ子の def の呼び出しにはまだ対応していません`
- `nested_local_before_assign.pto`：`def f():` の中で `x = 0`、`def g(): x += 1`、`g()`、そして `f()` → `x はこの関数の変数です（4行目で代入しています）` と、ヒント `外の x を書き換えるなら、関数の先頭に nonlocal x と書いてください`

```rust
assert_eq!(
    errs("def f():\n    def g(a):\n        return a\n    g(1)\n    g(\"s\")\nf()\n"),
    vec!["型が合いません：int と str"]
);
```

`tests/programs/nested_def.pto`（`# expect: python`）：隣接リストと `visited` を取り込む入れ子の def の DFS と、`nonlocal` で数える変数、既定値つきの入れ子の def、`sorted(a, key=k)` に入れ子の def、2段の入れ子と2段上への `nonlocal`、入れ子の def の中の `global`、`x + bump()`（`bump` が `nonlocal x` を増やす。Python は `x` を先に読む）、`s += t()`（`t` が `nonlocal s` を書き換える文字列）。

`tests/programs/nested_deep.pto` と `.out`：`def main():` の中の入れ子の def で、深さ 10^6 の再帰をする（計画1の `deep_recursion` と同じ深さ）。`.out` は計算した値。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --test programs -- nested nonlocal`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: 入れ子の def と nonlocal を入れる`

---

### Task 16: 仕上げ

**Files:**
- Modify: `README.md`、`docs/measurements.md`、`tests/cli.rs`、`docs/superpowers/plans/2026-12-05-potto-skeleton-carryover.md`

**Interfaces:**
- Consumes: Task 1〜15 のすべて。

- [ ] **Step 1: 提出の大きさのテストを書く** — `tests/cli.rs` に `build_output_fits_atcoder`：リスト・辞書・集合・内包表記・f 文字列の書式・無名関数を1つずつ使うプログラムの `potto build` の出力が 512 KiB 未満で、AtCoder と同じフラグで警告なく通ること。
- [ ] **Step 2: 通ることを確かめる** — `cargo test --test cli -- build_output_fits_atcoder`
- [ ] **Step 3: 測る** — 計画1の測り方で、`hello.pto` と `comprehensions.pto` の `potto run`（キャッシュが温まった後の、ソースを変えた再実行）を3回ずつ、事前コンパイルのやり直しを1回測り、`docs/measurements.md` に足す。既定の段で 1.0 秒を超えても、ここでは縮めない（計画6）。数字はそのまま書く。
- [ ] **Step 4: README を直す** — 使える機能の一覧に、この計画で入れたものを足す。「Python との違い」に、判断1・2・3・6・7・12・14 を利用者向けの言葉で足す。
- [ ] **Step 5: 持ち越しを直す** — 「計画2」の節を消し、この計画で後に回したもの（`zip(*a)`、スライスへの代入、`d.get(k)`、`str.lower` などのメソッドを値として使うこと、後で定義する入れ子の def の呼び出し）を、入れる計画の節に書く。「設計書との食い違い」に判断14を足す。
- [ ] **Step 6: すべてを確かめる** — `cargo test`、`cargo clippy --all-targets -- -D warnings`、`cargo fmt --check`
- [ ] **Step 7: コミット** — `docs: 計画2の測定と README と持ち越しをまとめる`
