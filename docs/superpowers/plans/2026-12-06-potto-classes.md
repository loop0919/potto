# potto クラス 実装計画（第1段階の計画3）

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Python の `class` で書いた UnionFind・セグメント木のモノイド・dataclass を、Python と同じ結果で `potto run` と `potto build` にかけられるようにする。

**Architecture:** 計画1・2の段（字句解析 → 構文解析 → 名前解決 → 型推論 → C++ 生成）に、それぞれ足す。構文に `class` 文、名前解決にクラスの名前・メソッドの本体・フィールドの集め方と `__init__` の検査、型にクラスの型 `Type::Class`、型推論にフィールドとメソッドと特殊メソッドの規則を足す。ランタイムには、参照カウントで共有するオブジェクトのハンドル `pt::Obj` と、生成したコードの特殊メソッドを表示・比べ・ハッシュにつなぐ部品（`runtime/object.hpp`）を足す。作った後に書き換えないクラスは、最後に C++ の値の構造体にする。

**Tech Stack:** 計画1・2と同じ（Rust 2024 / rustc 1.95.0、g++ 15.2.0 の `-std=gnu++23`、比較に python3 3.14）。依存は足さない。

**Spec:** `docs/superpowers/specs/2026-12-05-potto-design.md`（「9. クラス」と「型」の節）

**前の計画:** `docs/superpowers/plans/2026-12-05-potto-containers.md`。作りと名前はこれに従う。持ち越しの `docs/superpowers/plans/2026-12-05-potto-skeleton-carryover.md` の「計画3」の節は、`d.get(k)` を除いてこの計画の Task に入れた（`d.get(k)` は判断1）。

## この計画の範囲

計画1の表の「3. クラス」にあたる。
終えると、自作の UnionFind・Fenwick 木・モノイドを載せたセグメント木を貼って使える。

| 入れるもの | Task |
| --- | --- |
| `class` 文の構文 | 1 |
| ランタイムのオブジェクト（`pt::Obj`）と、特殊メソッドへのつなぎ | 2 |
| 名前解決：クラスの名前、メソッド、フィールドの集め方、`__init__` の検査、書けない形 | 3 |
| クラスの型、フィールド、メソッド、`__init__` のあるクラスの生成 | 4 |
| 比べと特殊メソッド（`__eq__`・`__hash__`・`__lt__`・`__add__`・`__sub__`・`__mul__`、`is`） | 5 |
| dataclass と表示（`__str__`・`__repr__`） | 6 |
| `None` を変数やフィールドに入れないこと、`is None` | 7 |
| 書き換えないクラスを値の構造体にする | 8 |
| README、測定、提出の大きさ、持ち越しの更新 | 9 |

入れないもの：継承、クラス変数、`@staticmethod`・`@classmethod`・`@property`、型引数のあるクラス（`class SegTree[S]`。計画4）、関数の値をフィールドに入れること（判断10）、`d.get(k)`、上の一覧にない特殊メソッド。

### この計画で設計者が決めたこと

作者に確かめてもらうため、まとめておく。

1. `None` は、変数・引数・フィールドに入れられない（設計書の「型」の節のとおり）。計画1は変数に入れることを許していたが、この計画でエラーにする。値を返さない関数の戻り値を、そのまま `print` に渡すことはできる。`d.get(k)` は、`None` を持てる型を設計するまで使えないままにする（持ち越しに書く）。
2. `@dataclass` は、引数なし（`@dataclass` と `@dataclass()`）だけを受け付ける。`@dataclass(order=True)` などと、`__init__` を書いたクラスへの `@dataclass` は「まだ対応していません」にする。
3. `__init__` のないフィールドだけのクラスは、既定値（`size: int = 1`）があっても、`@dataclass` がなくても dataclass として扱う（2026-12-06 の作者の決定）。Python では、`@dataclass` のないクラスの既定値はクラス変数になり、すべてのフィールドに既定値があれば `S()` で作れて、`S() == S()` が False（同じオブジェクトかどうかの比べ）になる。potto では True になる。違いが出るのはこの場合の `==`・`!=`・`in`・`count`・`index`・`remove` だけなので、README の「出力が違うもの」に書く。`__init__` のあるクラスの直下には、値のない型注釈（`parent: list[int]`）だけを書ける。
4. `__init__` は、すべての道で、すべてのフィールドに値を入れる。値を入れる前に `self.x` を読むこと、すべてのフィールドに値を入れる前に `self` をそのまま使うこと（メソッドを呼ぶ、引数に渡す）はエラーにする。Python ではその道に進んだときだけ AttributeError になる。
5. 書ける特殊メソッドは `__init__`・`__eq__`・`__hash__`・`__lt__`・`__str__`・`__repr__`・`__add__`・`__sub__`・`__mul__` だけで、ほかの `__名前__` のメソッド（`__gt__`・`__le__`・`__len__`・`__bool__` など）は「まだ対応していません」にする。書いたのに無視されて、意味が変わることを防ぐ。`__eq__` と `__lt__` の other はそのクラスの型、`__eq__` と `__lt__` の戻り値は bool、`__hash__` は int、`__str__` と `__repr__` は str に決める。
6. 大小の比べは `<` と `>`（Python と同じく `__lt__` の左右を入れ替えて使う）、並べ替え、`min`、`max` で使える。`<=` と `>=` はエラーにする（Python も `__le__` がなければ TypeError）。オブジェクトを含むタプルとリストの比べは、Python と同じく、最初に `==` でない要素で決める。
7. `is` と `is not` は、同じクラスのオブジェクトどうしにだけ使える。`x is None` は「まだ対応していません」にする（判断1で None を入れられないため）。
8. 使うメソッドは名前で決める。使うクラスのメソッドのうち、使うコードに `.名前` が出てくるものを使うとする。`__init__`・`__eq__`・`__hash__`・`__lt__`・`__str__`・`__repr__` はクラスを使えば使う。`__add__`・`__sub__`・`__mul__` は、使うコードに `+`・`-`・`*`（`+=` などを含む）があれば使う。使わないクラスとメソッドは生成せず、「型が決まりません」も出さない。組み込みの型の同じ名前のメソッド（`a.append(1)`）があると、使わないメソッドも使うことになり、引数の型が決まらなければ「型が決まりません」になる。
9. `__add__`・`__sub__`・`__mul__` の左右を入れ替えた形（`__radd__`）はない。`1 + v` はエラーにする（Python も TypeError）。`v += w` は `v = v + w` と同じ。使う演算の特殊メソッドの other の型が、ほかの既定の型を入れた後も決まらなければ、そのクラスの型にする（呼ばれないので出力は変わらない）。
10. 関数の値は、計画2の判断2のとおりフィールドに入れられない。`op` と `e` をフィールドに持つセグメント木は、型引数のあるクラスと一緒に、ライブラリの計画で扱う。
11. オブジェクトの真偽はいつも True（`if obj:`）。`__bool__` と `__len__` を書けないので、Python と同じになる。
12. 特殊メソッドを呼ぶ回数と順は、Python と違うことがある（並べ替えは C++ の安定な並べ替え、辞書はキーの探し方が違う）。特殊メソッドの中で出力したり値を書き換えたりするプログラムと、大小が一貫しない `__lt__`（いつも True を返すなど）では、出力が Python と違いうる。README の「出力が違うもの」に書く。
13. 値の構造体にするのは、次をすべて満たすクラスである：`__init__` の外でフィールドに代入しない、`__init__` が `self` を `self.x` の読み書きにしか使わない、`is` で比べない、同じオブジェクトかどうかで比べる `==`（`__eq__` のない、dataclass でないクラスの `==`・`in`・`count`・`index`・`remove`）とハッシュ（辞書のキーと集合の要素）に使わない、フィールドの型にそのクラス自身が（ほかのクラスを通しても）出てこない。
14. クラスの型の変数を、値が入る前に読むと（計画6の「型の 0 の値を読む」と同じ場面）、run は `オブジェクトを入れる前の変数を使いました` で止まる。build では検査しない。
15. クラスの名前は、呼んで作ることと型注釈にだけ使える。`C.x`、`f = C`、`map(C, a)` は「まだ対応していません」、`C = 1` はエラーにする。`class A()` と `class A(object)` は `class A` と同じに扱う。
16. メソッドと同じ名前のフィールドと、メソッドの最初の引数（`self`）への代入はエラーにする。メソッドを書き直すと（同じ名前の2つ目の def）、関数と同じく `redefined_func` にする。
17. dataclass の `==` は、Python 3.14 と同じく、同じオブジェクトなら True、そうでなければフィールドを順に `==` で比べる。

## Global Constraints

- 計画1と計画2の Global Constraints をすべて引き継ぐ（Rust と依存、g++ のフラグと警告、利用者に見せる文は日本語で `src/msg.rs` にまとめること、g++ のエラーを見せないこと、Python と意味を変えないこと、CC0、問題文を入れないこと、コミットの形、版 `0.1.0`、str をバイト列とすること、要素をコピーしないこと、`const` のハンドルが中身の変更を妨げないこと）。
- オブジェクトは、代入・引数・戻り値・要素として入れたときに共有する。`b = a` の後の `b.x = 1` で `a.x` も変わる。`[P()] * n` の要素は、どれも同じオブジェクトである。カウントは非アトミックで、循環した参照は回収しない（設計書の「生成する C++」）。
- ランタイムのヘッダーの順は `core, int, float, str, object, list, dict, iter, io, print, format, main` にする（`runtime/potto.hpp` と `src/driver.rs` の埋め込みの一覧の両方）。新しいヘッダーも tests/runtime.rs の組み合わせ（`POTTO_CHECKED` の 0 と 1、`-O0` と `-O2`、UBSan）で警告なく通ること。
- 生成する C++ の名前：クラスの構造体は `c_<名前>`、フィールドは `a_<名前>`、作る関数は `k_<名前>`、メソッドは `func_name(&format!("{クラス}_{メソッド}"), 番号)`（`f_<クラス>_<メソッド>_<番号>`）。特殊メソッドへのつなぎは、グローバル名前空間の `pt_str`・`pt_repr`・`pt_eq`・`pt_hash`・`pt_lt`。どれも `mangle` を通す。
- テストの期待値は手で書かず、python3（3.14）で作る。Python としても動くプログラムは `# expect: python` にする。dataclass のプログラムには `from dataclasses import dataclass` と `@dataclass` を書く。potto だけの書き方（`@dataclass` のないフィールドだけのクラス）を使うものは `.out` にし、その `.out` は `@dataclass` を足した Python で作る。
- 生成する C++ がコンテナの要素の `const&` を持つのは、変数からたどった左辺値だけである（`src/codegen/container.rs` の `can_hold_element_ref`）。この計画でも、一時変数を `({` 以外の形で作らない。フィールドの読み出し（`self.a[i]`）は、変数からたどる道に入れてよい。
- `unsupported(what)` の `what` に使う語は次のとおり：`継承`、`クラス変数`、`@staticmethod`、`@classmethod`、`@property`、`引数のある @dataclass`、`__init__ のある @dataclass`、`ここでの class`、`型引数のある class`、`クラスの直下のこの文`、`self への代入`、`__init__ の呼び出し`、`クラスの属性`、`クラスを値として使うこと`、`is None`、書けない特殊メソッドの名前そのもの（`__len__` など）。計画1の `class` は、Task 4 で使わなくなる。

## メッセージ

コンパイル時（`src/msg.rs`）。`{ty}` は `TypeStore::display` の文字列で、クラスはその名前になる。

| 関数 | 文言 |
| --- | --- |
| `no_attribute(ty, name)` | `{ty} に {name} というフィールドやメソッドはありません` |
| `field_outside_init(name)` | `フィールド {name} は、__init__ の中の self.{name} = ... か、クラスの直下の型注釈で作ります` |
| `field_unset(name)` | `__init__ が self.{name} に値を入れずに終わる道があります` |
| `field_before_set(name)` | `self.{name} に値を入れる前に読んでいます` |
| `self_before_fields()` | `__init__ ですべてのフィールドに値を入れる前に、self を使っています` |
| `init_return_value()` | `__init__ では値を返せません` |
| `method_without_self(name)` | `メソッド {name} に self の引数がありません` |
| `special_arity(name, n)` | `{name} は self を含めて {n} 個の引数で書きます` |
| `field_method_clash(name)` | `{name} はメソッドの名前なので、フィールドの名前にできません` |
| `redefined_class(name)` | `{name} はすでにクラスとして定義されています` |
| `dataclass_default_order(name)` | `既定値のないフィールド {name} は、既定値のあるフィールドより前に書きます` |
| `field_in_init_help(name)` | `インスタンスのフィールドは、__init__ の中で self.{name} = ... と書きます`（`__init__` のあるクラスの直下の、値のある型注釈への `unsupported("クラス変数")` のヒント） |
| `not_printable(ty)` | `{ty} は表示できません` |
| `printable_help()` | `表示するクラスには、__str__ か __repr__ を書きます` |
| `repr_help()` | `リストやタプルの中や dataclass のフィールドとして表示するクラスには、__repr__ が要ります` |
| `class_hash_help()` | `__eq__ を書いたクラスと dataclass を辞書のキーや集合の要素にするには、__hash__ も書きます`（`unhashable` のヒント） |
| `class_lt_help()` | `大小を比べるクラスには __lt__ を書きます。使えるのは <、>、並べ替え、min、max です`（`op_types` のヒント） |
| `is_help()` | `is は同じクラスのオブジェクトどうしにだけ使えます`（`op_types("is", …)` のヒント） |
| `none_value()` | `None は変数やフィールドに入れられません` |
| `none_value_help()` | `第1段階の potto では、None は値を返さない関数の戻り値としてだけ使えます` |
| `detail_no_decorated_def()`（文言を変える） | `デコレータのあとに def か class がありません` |

メソッドの呼び出しの `arg_count`・`unknown_kw` の func は `{クラス}.{メソッド}`（`UnionFind.find`）、作る呼び出しの func はクラスの名前にする。

実行時（ランタイム。`{file}:{line}: 実行時エラー: {message}` の形は計画1のまま）：

| 場面 | message | build でも止めるか |
| --- | --- | --- |
| 何も指さないオブジェクトのフィールドやメソッドを使った（判断14） | `オブジェクトを入れる前の変数を使いました` | いいえ |

## Review Focus

1. 共有。`[P()] * n` が1つのオブジェクトを共有すること、`b = a` の後の `b.x = 1`、関数に渡したオブジェクトの書き換え、リストと辞書に入れたオブジェクトの書き換えが Python と同じに見えること。値の構造体（Task 8）にしても、どの出力も変わらないこと（Task 4 の `class_methods`、Task 8 の `class_value`）。
2. フィールドと評価の順。`self.parent[x] = self.find(self.parent[x])`、`p.v + bump(p)`（bump が p.v を変える）、`a[i].v += f()`、受け手を引数より先に評価すること、ユーザーの関数を呼ぶ式をまたいで `self.a[i]` の参照を持たないこと（Task 4 の `class_order`）。
3. 表示。リストやタプルの中の dataclass、文字列のフィールドの引用符、float のフィールド（`1.0`）、入れ子の dataclass、`print(obj)` と `print([obj])` での `__str__` と `__repr__` の使い分け（Task 6 の `class_dataclass`・`class_print`）。
4. 貼ったライブラリの使わない部分。使わないメソッドの引数の型が決まらなくてもエラーにならないこと、使わないクラスを生成しないこと、組み込みの型と同じ名前のメソッドの扱い（判断8。Task 4 の単体テスト）。
5. 比べ。`__lt__` での並べ替えが安定なこと、`max` が同じ大きさの最初の要素を返すこと、`__lt__` では同じ大きさだが `==` でないオブジェクトを含むタプルの比べ、`__eq__` が False を返しても同じオブジェクトなら `in` と `count` が見つけること（Task 5 の `class_special`）。

## ファイルの構成

| ファイル | 役割 |
| --- | --- |
| `src/syntax/ast.rs`、`src/syntax/parser/stmt.rs` | `StmtKind::Class(ClassDef)` と、その読み取り（Task 1） |
| `src/sema/resolve/class.rs`（新） | クラスの形の検査、フィールドの集め方、`__init__` の検査（Task 3） |
| `src/sema/infer/class.rs`（新） | クラスの表、フィールドとメソッドの型付け、作る呼び出し、使うメソッド、特殊メソッドの規則（Task 4〜6） |
| `src/sema/infer/none.rs`（新） | `None` の置き場所の検査（Task 7） |
| `src/sema/value_class.rs`（新） | 値の構造体にするクラスを決める（Task 8） |
| `src/codegen/class.rs`（新） | 構造体・作る関数・メソッド・特殊メソッドへのつなぎ・フィールドの読み書きの生成（Task 4〜8） |
| `runtime/object.hpp`（新） | `pt::Obj`、`pt::ValueObj`、特殊メソッドへのつなぎ（Task 2） |
| `runtime/tests/object_test.cpp`（新） | `object.hpp` の単体テスト。tests/runtime.rs が runtime_test.cpp と同じ組み合わせで動かす |

---

### Task 1: class 文の構文

**Files:**
- Modify: `src/syntax/ast.rs`、`src/syntax/parser/stmt.rs`、`src/msg.rs`、`src/sema/resolve/mod.rs`、`src/sema/infer/stmt.rs`、`src/codegen/stmt.rs`

**Interfaces:**
- Produces:
  - `StmtKind::Class(ClassDef)`。`pub struct ClassDef { pub name: Ident, pub bases: Option<Vec<Expr>>, pub decorators: Vec<Expr>, pub body: Block }`。`bases` は `( )` を書かなければ None、`class A():` なら空の Vec。本体は、ふつうのブロックとして読む（どの文を書けるかは Task 3 が決める）。
  - dump は `(class {@デコレータ...} 名前 {(基底 ...)} [本体])`。`bases` が None なら `( )` を出さない。
  - `parse_decorated` は、デコレータの後の `def` と `class` を受け付ける。どちらでもなければ `detail_no_decorated_def()`（文言を変える）。
  - `each_def_in` は class の本体に入る（メソッドと、その中の入れ子の def も渡す）。`each_stmt_expr_in` は class の本体に入らない。
  - この Task の間は、名前解決が class 文に `unsupported("class")` を出す（位置は計画1と同じく `class` の語）。型推論は class 文を飛ばし、生成には届かない。tests/errors の計画1の期待値は変わらない。

- [ ] **Step 1: 失敗するテストを書く**

`src/syntax/parser/stmt.rs` のテストの `skipped_statements` から class の行を消し、次を足す：

```rust
assert_eq!(md("class A:\n  pass\nx = 1\n").0, "(class A [(pass)])\n(assign x 1)");
assert_eq!(
    md("@dataclass\nclass S:\n  a: int\n  b: int = 0\n").0,
    "(class @dataclass S [(annassign a int) (annassign b int 0)])"
);
assert_eq!(
    md("class A():\n  def f(self):\n    return 1\n").0,
    "(class A () [(def f (self) [(return 1)])])"
);
assert_eq!(md("class A(B, C): pass").0, "(class A (B C) [(pass)])");
assert_eq!(md("class A(metaclass=M): pass").1, vec![msg::unsupported("継承")]);
assert_eq!(md("class A[T]: pass").1, vec![msg::unsupported("型引数のある class")]);
assert_eq!(md("@dataclass\nx = 1\n").1, vec![syntax_msg(&msg::detail_no_decorated_def())]);
let (d, errs) = md("class A:\nx = 1\n");
assert_eq!(errs.len(), 1, "{errs:?}"); // ブロックがない（def と同じ診断）
assert!(d.ends_with("(assign x 1)"), "{d}");
```

`(annassign a int)` の形は、計画1の値のない型注釈の dump に合わせる（違えば、そちらに合わせてテストを直す）。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib syntax::parser`
- [ ] **Step 3: 実装する** — `parse_class(start, decorators)` を `parse_def` と並べて書く。`[` が名前の後に来たら `skip_stmt(msg::unsupported("型引数のある class"))`。`( )` の中は呼び出しの引数と同じに読み、名前つき引数があれば `skip_stmt(msg::unsupported("継承"))`。`ast.rs` の網羅的な match（`each_stmt_expr_in`・`each_def_in`・`dump_stmt`）、名前解決の `stmt`、型推論の文、生成の文、名前解決のテスト用の `occ_stmt` に Class の腕を足す。
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: class 文を読めるようにする`

---

### Task 2: ランタイムのオブジェクト

**Files:**
- Create: `runtime/object.hpp`、`runtime/tests/object_test.cpp`
- Modify: `runtime/potto.hpp`、`src/driver.rs`、`runtime/core.hpp`（実行時の文言）、`runtime/tests/cases.cpp`、`tests/runtime.rs`

**Interfaces:**
- Produces（`namespace pt`。生成するコードはこれだけを使う）：

```cpp
struct ValueObj {};  // 値の構造体（Task 8）の基底。ADL で pt の関数を見つけるためだけにある

template <class T>
class Obj {          // 参照カウントで共有するオブジェクト。T は生成した構造体（フィールドだけを持つ）
 public:
  using pt_class = T;
  Obj() noexcept;                                     // 何も指さない（変数の既定の値）
  template <class... A> static Obj make(A&&... a);    // T{a...} を作る
  // コピーでカウントを増やし、0 になったら消す。ムーブ、代入も
  T* operator->() const;     // POTTO_CHECKED が 1 なら、何も指さないとき fail(msg::unset_object)
  bool same(const Obj& o) const noexcept;             // 同じオブジェクトか（is）
  u64 id() const noexcept;                            // 同じオブジェクトなら同じ値
};

template <class T> concept UserClass = /* Obj<U> か、ValueObj から派生した型 */;

// 生成したコードは、クラスごとにグローバル名前空間に次を書く（使うものだけ）。下の関数が ADL で呼ぶ。
//   pt::Str pt_str(const C&);  pt::Str pt_repr(const C&);  bool pt_eq(const C&, const C&);
//   pt::u64 pt_hash(const C&); bool pt_lt(const C&, const C&);
template <UserClass T> Str to_str(const T& x);                       // pt_str(x)
template <UserClass T> Str repr(const T& x);                         // pt_repr(x)
template <UserClass T> u64 hash(const T& x);                         // pt_hash(x)
template <UserClass T> bool truthy(const T&);                        // いつも true
template <UserClass T> bool operator==(const T& a, const T& b);      // Obj は a.same(b) || pt_eq(a, b)、値の構造体は pt_eq(a, b)
template <UserClass T> bool operator<(const T& a, const T& b);       // pt_lt(a, b)
template <UserClass T> bool operator>(const T& a, const T& b);       // pt_lt(b, a)
template <UserClass T> std::partial_ordering operator<=>(const T& a, const T& b);
// a == b なら equivalent、pt_lt(a, b) なら less、pt_lt(b, a) なら greater、どれでもなければ unordered
```

- 実行時の文言 `msg::unset_object` = `オブジェクトを入れる前の変数を使いました`。
- `==` が `same` を先に見るのは、Python のリストの `==`・`in`・`count`・`index` と辞書の探し方が、同じオブジェクトを先に見るからである。利用者のコードの `==` は、生成したコードが `pt_eq` を直接呼ぶ（Task 5）。
- `<=>` は、Python のタプルとリストの比べ（最初に `==` でない要素の `<` で決める）を、`std::tuple` と `pt::List` の比べで再現するためにある。

- [ ] **Step 1: 失敗するテストを書く**

`runtime/tests/object_test.cpp`：グローバル名前空間に `struct P { pt::i64 x; };` と、`pt::Obj<P>` の5つのつなぎ（`pt_repr` は `P(x)`、`pt_eq` は x が等しいか、`pt_hash` は x のハッシュ、`pt_lt` は x の `<`）を書き、次を確かめる。
- `auto a = pt::Obj<P>::make(1); auto b = a; b->x = 5;` の後 `a->x == 5` と `a.same(b)`。
- `pt::to_str(pt::List<pt::Obj<P>>{a, c}) == "[P(5), P(2)]"`、`pt::to_str(a)`、`pt::repr(std::tuple{a, pt::i64{1}})`。
- `pt::Dict<pt::Obj<P>, pt::i64>` に入れて引ける。`pt_eq` がいつも false のクラス Q でも、`pt::List<pt::Obj<Q>>{q}.count(q) == 1`。
- `sort` が `pt_lt` で安定に並べる（同じ x の要素は元の順）。
- `pt_lt` では同じ大きさで `pt_eq` が false の2つ `u`、`v` について、`std::tuple{u, 1} < std::tuple{v, 2}` が false（Python と同じ）、`std::tuple{u, 1} < std::tuple{u, 2}` が true。
- `ValueObj` から派生した `struct V : pt::ValueObj { pt::i64 x; };` と、そのつなぎでも、表示・`==`・辞書のキーが動く。
- `pt::truthy(a)` が true。

`runtime/tests/cases.cpp` に `unset_object`：何も指さない `pt::Obj<P>` の `->x` を読む。tests/runtime.rs の `Want` に、POTTO_CHECKED が 1 のとき `オブジェクトを入れる前の変数を使いました` で止まることを足す。tests/runtime.rs の `unit_tests!` に object_test を足す。`src/driver.rs` の `runtime_files_follow_potto_hpp` は、object.hpp を足すと一覧の順を確かめる。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --test runtime`
- [ ] **Step 3: 実装する** — object.hpp は str.hpp の後、list.hpp の前に置く（list.hpp・dict.hpp・print.hpp の中の `pt::repr`・`pt::hash`・`pt::truthy` の修飾した呼び出しが、定義の時点でこの関数テンプレートを見つけるため）。
- [ ] **Step 4: 通ることを確かめる** — `cargo test --test runtime`、`cargo test --lib driver`
- [ ] **Step 5: コミット** — `feat: ランタイムにオブジェクトのハンドルと特殊メソッドへのつなぎを足す`

---

### Task 3: クラスの名前解決

**Files:**
- Create: `src/sema/resolve/class.rs`
- Modify: `src/sema/resolve/mod.rs`、`src/sema/resolve/nested.rs`、`src/sema/infer/stmt.rs`、`src/msg.rs`

**Interfaces:**
- Consumes: Task 1 の `ClassDef`。
- Produces:
  - `Ref::Class(NodeId)`（class 文の `Stmt.id`）。名前解決のテストの `show` は `class` と出す。
  - `Resolution` に次を足す。

```rust
/// モジュール直下のクラス（class 文の順）。Type::Class の番号はこの番号。
pub classes: Vec<ClassRes>,
/// メソッドの def 文の id → classes の番号。
pub method_class: HashMap<NodeId, usize>,

pub struct ClassRes {
    pub stmt: NodeId,
    pub name: String,
    /// @dataclass を付けたか、__init__ がなくクラスの直下にフィールドがある。
    pub dataclass: bool,
    /// クラスの直下の注釈の順、その後 __init__ で初めて代入した順。
    pub fields: Vec<FieldRes>,
    /// メソッドの名前と def 文の id（書いた順）。
    pub methods: Vec<(String, NodeId)>,
}
pub struct FieldRes {
    pub name: String,
    /// クラスの直下の注釈の文の id。__init__ でだけ作るフィールドは None。
    pub ann: Option<NodeId>,
    /// 作った位置（注釈の名前か、最初の self.x の x）。
    pub span: Span,
}
```

  - メソッドの本体は、モジュール直下の def と同じく後でたどる（`Owner::Def(メソッドの id)`、引数は `VarKind::Param`）。メソッドは `res.funcs` に入れず、名前として見えない（メソッドの中の `find(x)` はモジュールの `find` を指す。Python と同じ）。
  - クラスの名前は def の名前と同じく扱う：モジュールのコードで class 文より前に使えば `used_before_def`、代入すれば `redefined_class`、同じ名前の def と class は後の方に `redefined_func` か `redefined_class`。
  - この Task の後は、名前解決は class 文に `unsupported("class")` を出さない。代わりに型推論が class 文に出す（位置は `class` の語。Task 4 で消す）。型推論は `Ref::Class` の名前を毒にする。

名前解決が出す診断（設計者の判断2〜5、15、16）：

| 書き方 | 診断 |
| --- | --- |
| def の中か、モジュールの if・for・while の中の class、class の中の class | `unsupported("ここでの class")` |
| `object` 以外の基底 | `unsupported("継承")` |
| `@dataclass(…)`（引数あり） | `unsupported("引数のある @dataclass")` |
| `@dataclass`・`@dataclass()`・`@dataclasses.dataclass` 以外のクラスのデコレータ | `unsupported("デコレータ")` |
| `@staticmethod`・`@classmethod`・`@property` | `unsupported("@staticmethod")` など（`@` を付けた名前） |
| ほかのメソッドのデコレータ | `unsupported("デコレータ")`（型推論の `signature` はメソッドには出さない） |
| クラスの直下の、名前への代入 | `unsupported("クラス変数")` |
| クラスの直下の、def・名前への型注釈・`pass`・文字列の式以外の文 | `unsupported("クラスの直下のこの文")` |
| 引数のないメソッド | `method_without_self(name)` |
| 一覧にない `__名前__` のメソッド | `unsupported("__名前__")` |
| `__hash__`・`__str__`・`__repr__` の引数が1つでない、`__eq__`・`__lt__`・`__add__`・`__sub__`・`__mul__` が2つでない | `special_arity(name, n)` |
| 同じ名前のメソッドを2つ | `redefined_func(name)` |
| メソッドと同じ名前のフィールド | `field_method_clash(name)` |
| `@dataclass` と `__init__` | `unsupported("__init__ のある @dataclass")` |
| `__init__` のあるクラスの直下の、値のある型注釈 | `unsupported("クラス変数")`、ヒント `field_in_init_help(name)` |
| メソッドの最初の引数への代入（`=`・`+=`・`for` の変数・`nonlocal` で書き換え） | `unsupported("self への代入")` |
| `__init__` 以外のメソッドと、`__init__` の中の入れ子の def・無名関数で、フィールドでない `self.x` に代入 | `field_outside_init(x)` |
| `__init__` の中の `return 値` | `init_return_value()` |

`__init__` の検査（判断4。型を使わず、文の並びをたどる）：
- 値の入ったフィールドの集まりを、文の順に持つ。`if` の後は、すべての枝（`else` がなければ空の枝も）の共通部分にする。`for`・`while` の本体で入れたものは、ループの後には数えない（本体の中では、入れた後に読んでよい）。
- 代入文は、右辺を見てから左辺を見る。`self.x += 1` は読みとして数える。
- 値の入っていない `self.x` を読めば `field_before_set(x)`。
- `return` と本体の終わりで、値の入っていないフィールドがあれば `field_unset(x)`（フィールドごとに1回。位置は `return` か、`__init__` の名前）。
- すべてのフィールドに値が入る前に、`self` を `self.x` の読み書き以外で使えば `self_before_fields()`（メソッドの呼び出し、引数に渡す、入れ子の def・無名関数・内包表記の中で `self` を使う）。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/resolve/mod.rs` のテスト（名前解決だけを通す `errs` と `show`）に：

```rust
let s = show("class P:\n  def __init__(self, a):\n    self.a = a\np = P(1)\n");
assert!(s.contains("P@1:7=class") && s.contains("P@4:5=class"), "{s}");
assert!(s.contains("a@3:14=p") && s.contains("self@3:5=p"), "{s}"); // self も a も引数
let ok = |s: &str| assert_eq!(errs(s), Vec::<String>::new(), "{s}");
ok("class A(object):\n  pass\n");
ok("class A():\n  '''doc'''\n  x: int\n");
ok("class U:\n  def __init__(self, n):\n    self.p = [-1] * n\n    if n > 0:\n      self.k = 1\n    else:\n      self.k = 2\n    self.s = self.k\n");
assert_eq!(errs("class A(B):\n  pass\n"), vec![msg::unsupported("継承")]);
assert_eq!(errs("class A:\n  x = 0\n"), vec![msg::unsupported("クラス変数")]);
assert_eq!(errs("class A:\n  @staticmethod\n  def f(): pass\n"), vec![msg::unsupported("@staticmethod")]);
assert_eq!(errs("@dataclass(order=True)\nclass A:\n  x: int\n"), vec![msg::unsupported("引数のある @dataclass")]);
assert_eq!(errs("def f():\n  class A:\n    pass\n"), vec![msg::unsupported("ここでの class")]);
assert_eq!(errs("class A:\n  def __len__(self): return 0\n"), vec![msg::unsupported("__len__")]);
assert_eq!(errs("class A:\n  def __lt__(self): return True\n"), vec![msg::special_arity("__lt__", 2)]);
assert_eq!(errs("class A:\n  def f(): return 1\n"), vec![msg::method_without_self("f")]);
ok("class A:\n  x: int = 0\n"); // @dataclass がなくても dataclass（判断3）
assert_eq!(errs("class A:\n  def __init__(self):\n    self.f = 1\n  def f(self): pass\n"), vec![msg::field_method_clash("f")]);
assert_eq!(errs("class A:\n  def __init__(self):\n    self.x = 1\n  def g(self):\n    self.y = 2\n"), vec![msg::field_outside_init("y")]);
assert_eq!(errs("class A:\n  def __init__(self, c):\n    if c:\n      self.x = 1\n"), vec![msg::field_unset("x")]);
assert_eq!(errs("class A:\n  def __init__(self):\n    for i in range(3):\n      self.x = i\n"), vec![msg::field_unset("x")]);
assert_eq!(errs("class A:\n  def __init__(self):\n    self.x = self.x + 1\n"), vec![msg::field_before_set("x")]);
assert_eq!(errs("class A:\n  def __init__(self):\n    self.g()\n    self.x = 1\n  def g(self): pass\n"), vec![msg::self_before_fields()]);
assert_eq!(errs("class A:\n  def __init__(self):\n    self.x = 1\n    return 2\n"), vec![msg::init_return_value()]);
assert_eq!(errs("class A:\n  def f(self):\n    self = 1\n"), vec![msg::unsupported("self への代入")]);
assert_eq!(errs("A = 1\nclass A:\n  pass\n"), vec![msg::redefined_class("A")]);
assert_eq!(errs("x = A()\nclass A:\n  pass\n"), vec![msg::used_before_def("A", 2)]);
```

基底の式（`B`）とデコレータの式は名前解決しない（`B は定義されていません` を足さない）。書けないデコレータを付けたメソッドは、ほかの検査（`method_without_self` など）をしない。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib sema::resolve`
- [ ] **Step 3: 実装する** — 形の検査と `__init__` の検査は `resolve/class.rs` に置く。`collect_defs`（名前解決）に class の名前を集める `class_names` を足し、`visible`・`read_outside`・`global_ident`・`func_named`・`write`・`aug_write`・`module_assigned`・`collect_names` に class の名前の扱いを足す。
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: クラスの名前解決と __init__ の検査を入れる`

---

### Task 4: クラスの型と生成

**Files:**
- Create: `src/sema/infer/class.rs`、`src/codegen/class.rs`
- Modify: `src/sema/types.rs`、`src/sema/checked.rs`、`src/sema/infer/{mod,func,expr,stmt,method,container,iter,value}.rs`、`src/codegen/{mod,names,expr,stmt,container,iter}.rs`、`src/msg.rs`
- Test: `src/sema/infer/class.rs` のテスト、`src/codegen/tests.rs`、`tests/programs/{class_unionfind,class_methods,class_order}.pto`、`tests/errors/class_no_attribute.pto`

**Interfaces:**
- Consumes: Task 2 の `pt::Obj`、Task 3 の `Resolution::classes`・`method_class`・`Ref::Class`。
- Produces:
  - `Type::Class(usize)`（`Resolution::classes` の番号）。`TypeStore` に `pub class_names: Vec<String>` を足し、`display` はクラスの名前を出す。`unify` は同じ番号どうしだけ合う。型注釈のクラスの名前（`p: P`、`list[P]`）は `ann_type_inner` が Class にする。
  - `checked.rs`：

```rust
pub struct Checked { /* 今のもの */ pub classes: Vec<ClassInfo> }
pub struct ClassInfo {
    pub stmt: NodeId,
    pub name: String,
    /// 使うクラスか（判断8）。使わないクラスは fields が空で、生成しない。
    pub used: bool,
    pub dataclass: bool,
    /// 値の構造体にするか（Task 8 まで false）。
    pub value: bool,
    /// フィールドの名前と型（ClassRes::fields の順）。
    pub fields: Vec<(String, Type)>,
    /// __init__ の Checked::functions の番号。
    pub init: Option<usize>,
    /// 使う特殊メソッドの名前（"__eq__" など）と Checked::functions の番号。
    pub specials: Vec<(String, usize)>,
}
pub struct Function { /* 今のもの */ pub class: Option<usize> }   // メソッドならクラスの番号
OpImpl::MethodCall { func: usize }   // 受け手は呼び出しの関数の位置の Attribute の左
OpImpl::Construct { class: usize }
```

  - 型推論：
    - `collect_defs` は、メソッドも `DefInfo` にして slot を作る（`Checked::functions` には、使うメソッドを文の順に入れる）。最初の引数の型は `Type::Class(番号)`。`__init__` の戻り値は None。
    - フィールドの型は、クラスごとに1つの型変数で持つ。クラスの直下の注釈、`__init__` の `self.x: T = v` の注釈、すべてのフィールドへの代入と単一化する。
    - 使うものを決める（判断8）：`used_defs` の幅優先で、`Ref::Class` の名前でクラスを使うものにし、`__init__`・`__eq__`・`__hash__`・`__lt__`・`__str__`・`__repr__` を足す。使うコードの `Attribute(_, 名前)` で、使うクラスのその名前のメソッドを足す。`+`・`-`・`*`（`+=`・`-=`・`*=` を含む）で `__add__`・`__sub__`・`__mul__` を足す。新しく使うクラスや名前が出なくなるまで繰り返す。
    - `Rule::Attr(String)`（引数は受け手）と `Rule::SetAttr(String)`（受け手と値）を足す。受け手が Class ならフィールドの型を返すか単一化し、フィールドでなければ `no_attribute`。Class でなければ計画2の文言のまま（`unsupported("メソッドを値として使うこと")` など）。受け手が決まるまで待ち、既定の型は入れない。
    - `method_rule` に Class の腕を足す。メソッドがあれば、`infer_user_call` と同じ規則（位置、名前つき、既定値）で受け手以外の引数を当て、`OpImpl::MethodCall`。名前がフィールドなら `method_unavailable(ty, name)`、`__init__` なら `unsupported("__init__ の呼び出し")`、どちらでもなければ `no_attribute`。
    - クラスの名前の呼び出しは `OpImpl::Construct`。`__init__` があればその引数（self を除く）、なければ引数なし（dataclass は Task 6）。
    - クラスの名前を呼ばずに使えば `unsupported("クラスを値として使うこと")`、`C.x` は `unsupported("クラスの属性")`。
    - フィールドへの代入は、関数の値を入れられない場所（計画2の `func_escape`）として数える。
    - 使うクラスのフィールドの型が決まらなければ、フィールドの位置に `unresolved()`。
    - この Task では、クラスを含む型の `hashable` と `orderable` は false、`print`・`str`・f 文字列にクラスを含む型を渡せば `not_printable(ty)` とヒント `printable_help()`（Task 6 で広げる）。`==`・`!=`・`is` は計画2の「使えません」のまま（Task 5）。
  - 生成：
    - `names.rs` の `cpp_type` と `param_type` は、クラスの C++ の型の綴りの表（`&[String]`。番号 → `pt::Obj<c_P>`、Task 8 では値の構造体の `c_P`）を引数に取る。クラスは値で渡す（`pt::Obj` のコピー。受け手を呼び出しの途中で消さないため）。
    - プログラムの並び：`#include` → 使うクラスの `struct c_P;` → 構造体の定義（`struct c_P { フィールドの型 a_x{}; ... };`。値の構造体を持つ構造体は、その後に置く）→ つなぎの宣言 → モジュールの変数 → 関数・メソッド・作る関数の宣言 → つなぎ・作る関数・関数・メソッドの定義 → `potto_main` → `main`。
    - この Task では、使うクラスごとに `bool pt_eq(const T& a, const T& b) { return a.same(b); }` を書く（`in`・`count` が `==` を使うため。Task 5 で `__eq__` を足す）。
    - 作る関数 `k_P(引数...)` は `auto self = pt::Obj<c_P>::make();` の後、`__init__` があればそれを呼び、`self` を返す。呼び出しの位置での引数の並べ方と既定値は、計画1の `call_def` と同じにする（`call_def` を、名前と既定値の並びを受け取る形に分けてよい）。
    - メソッドの呼び出しは `f_P_find_3(受け手, 引数...)`。受け手を先に、引数を左から評価する（`seq`）。
    - フィールドの読み出しは `(受け手)->a_x`、代入は Python と同じく値、受け手の順に評価して `受け手->a_x = 値`。`x.f += v` は受け手を1回だけ評価する。
    - `calls_user` は `MethodCall`・`Construct` で true。`is_simple` は、フィールドの読み出しを共有する変数（`shared`）の読み出しと同じに扱う。`rooted_at_var` は、フィールドの読み出しを道に含めてよい（`self.a[i]`）。
    - `Gen::new` の `defs` には、`each_def_in` がメソッドも入れる。class 文そのものは何も生成しない。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/infer/class.rs` のテスト（`super::tests::{errs, has_types}` を使う。フィールドの型は、使うクラスの `Checked::classes` から `P.x: int` の形で並べる `fields(src)` を足す）：

```rust
const P: &str = "class P:\n  def __init__(self, x):\n    self.x = x\n    self.ys = []\n  def add(self, y):\n    self.ys.append(y)\n    return len(self.ys)\n";
assert!(has_types(&format!("{P}p = P(1)\nn = p.add(2.5)\n"), &["p: P", "n: int"]));
assert_eq!(fields(&format!("{P}p = P(1)\np.add(2.5)\n")), "P.x: int\nP.ys: list[float]");
assert_eq!(errs(&format!("{P}P(1)\nP(\"a\")\n")), vec!["型が合いません：int と str"]);
assert_eq!(errs(&format!("{P}p = P(1)\np.z = 3\n")), vec!["P に z というフィールドやメソッドはありません"]);
assert_eq!(errs(&format!("{P}P()\n")), vec!["P の引数の数が合いません（1 個のところに 0 個）"]);
assert_eq!(errs(&format!("{P}P(1).add(1, 2)\n")), vec!["P.add の引数の数が合いません（1 個のところに 2 個）"]);
assert_eq!(errs(&format!("{P}f = P\n")), vec![msg::unsupported("クラスを値として使うこと")]);
assert_eq!(errs(&format!("{P}P.add\n")), vec![msg::unsupported("クラスの属性")]);
assert_eq!(errs(&format!("{P}p = P(1)\ng = p.add\n")), vec![msg::unsupported("メソッドを値として使うこと")]);
// 使わないメソッドは、引数の型が決まらなくてもよい（判断8）
assert_eq!(errs("class Q:\n  def __init__(self):\n    self.v = 0\n  def same(self, a, b):\n    return a == b\nq = Q()\nprint(q.v)\n"), Vec::<String>::new());
// 使わないクラスは、フィールドの型が決まらなくてもよい
assert_eq!(errs("class Q:\n  def __init__(self, a):\n    self.a = a\nprint(1)\n"), Vec::<String>::new());
// 組み込みの型と同じ名前のメソッドは、使うものになる（判断8）
assert_eq!(errs("class Q:\n  def __init__(self):\n    self.v = 0\n  def append(self, a):\n    return a\nq = Q()\nb = [1]\nb.append(2)\n"), vec!["型が決まりません"]);
assert_eq!(errs("class Q:\n  def __init__(self, f):\n    self.f = f\nQ(abs)\n")[0], msg::func_escape());
```

`src/codegen/tests.rs` に：上の P を使うプログラムの `build` の出力が `struct c_P`、`pt::Obj<c_P>`、`k_P(`、`->a_ys` を含むこと、使わないクラス Q の `c_Q` を含まないこと。

`tests/programs/`（すべて `# expect: python`）：
- `class_unionfind.pto` と `.in`：配列で親と大きさを持つ UnionFind（`find` は再帰で経路を縮める、`union` は大きさで繋ぐ、`same`、`size`）。1行目に N Q、続く Q 行に `t u v`（t が 0 なら繋ぐ、1 なら同じなら 1 を出す）。最後に各頂点の `size` を出す。入力は自分で作る。
- `class_methods.pto`：メソッドからメソッドを呼ぶ、メソッドと `__init__` の名前つき引数と既定値、オブジェクトを返すメソッド、`b = a` の後の `b.x = 1`、`[P(0)] * 3` の1つを書き換えて全部を出す、`[P(i) for i in range(3)]`、関数に渡したオブジェクトの書き換え、辞書の値にしたオブジェクトの書き換え、`self` を使う入れ子の def と無名関数、モジュールの変数のオブジェクトを def から書き換える、`sorted(ps, key=lambda p: p.x)`、`if p:`。出力はフィールドの値だけにする（オブジェクトの表示は Task 6）。
- `class_order.pto`：`self.parent[x] = self.find(self.parent[x])` を含む UnionFind の経路の縮め方、`p.v + bump(p)`（bump は p.v を増やして 0 を返す）、`a[i].v += f()`（f は a[i].v を書き換える）、`p.ys[p.k()] = p.k()`（k は呼ぶたびに数を増やす）。

`tests/errors/class_no_attribute.pto`：`p.z = 3` → `P に z というフィールドやメソッドはありません`。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib sema::infer::class`、`cargo test --test programs -- class`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: クラスの型とフィールドとメソッドを入れる`

---

### Task 5: 比べと特殊メソッド

**Files:**
- Modify: `src/sema/infer/{class,expr,container,method,iter,func}.rs`、`src/sema/checked.rs`、`src/codegen/{class,expr}.rs`、`src/msg.rs`
- Test: `src/sema/infer/class.rs` のテスト、`tests/programs/class_special.pto`、`tests/errors/{class_le,class_sort_no_lt,class_eq_unhashable}.pto`

**Interfaces:**
- Consumes: Task 4。
- Produces:
  - 特殊メソッドの型（判断5）：`__eq__` と `__lt__` の other はそのクラスの型で戻り値は bool、`__hash__` は int、`__str__` と `__repr__` は str。型注釈と合わなければ計画1の型の不一致。
  - `CmpImpl::Object`：同じクラスどうしの `==`・`!=`・`<`・`>`。生成は `pt_eq(l, r)`、`!pt_eq(l, r)`、`pt_lt(l, r)`、`pt_lt(r, l)`。`CmpImpl::Is`：`is`・`is not`。生成は `l.same(r)`、`!l.same(r)`。
  - `is` の左右が同じクラスでなければ `op_types("is", l, Some(r))` とヒント `is_help()`（None は Task 7）。
  - `<` と `>` は `__lt__` があるときだけ。`<=` と `>=` と、`__lt__` のないクラスの `<`・`>` は `op_types` とヒント `class_lt_help()`。
  - `orderable`：クラスは `__lt__` があるとき true。クラスを含むタプルとリストは、含むクラスがすべて `__lt__` を持つとき true。ただし `<=` と `>=` は、クラスを含むタプルとリストに使えない（`op_types` とヒント `class_lt_help()`）。並べ替え・`sorted`・`min`・`max` が `orderable` で拒んだときも、ヒント `class_lt_help()` を付ける。
  - `hashable`：`__hash__` があれば true。`__eq__` があって `__hash__` がなければ false。どちらもなければ true（同じオブジェクトかどうかで引く）。dataclass は Task 6。false のときの `unhashable` に、ヒント `class_hash_help()` を付ける。
  - `+`・`-`・`*` の左がクラスで、そのメソッドがあれば、右を other と単一化して戻り値の型にする。`OpImpl::ClassBinary { func: usize }`、生成は `f_P___add___4(l, r)`。`+=` などは同じ呼び出しの結果を入れ直す。左がクラスでなければ計画1の `op_types`（判断9）。
  - 使う演算の特殊メソッドの other が、既定の型を入れる回のすべてで決まらなければ、そのクラスの型と単一化する（判断9）。
  - 生成するつなぎ（使うクラスごと）：`pt_eq` は `__eq__` があればそれを呼び、なければ `a.same(b)`。`pt_hash` は `hashable` なら書き、`__hash__` があれば `pt::hash(pt::i64{戻り値})`、なければ `pt::hash(static_cast<pt::i64>(x.id()))`。`pt_lt` は `__lt__` があれば書く。
  - `calls_user`：利用者の特殊メソッド（`__init__` 以外）を持つクラスを含む型の値を受け取る比べ・演算・組み込み関数・メソッド・辞書と集合の操作は true。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/infer/class.rs` のテストに：

```rust
const K: &str = "class K:\n  def __init__(self, v):\n    self.v = v\n  def __lt__(self, o):\n    return self.v < o.v\n";
assert_eq!(errs(&format!("{K}print(K(1) < K(2), K(1) > K(2))\n")), Vec::<String>::new());
assert_eq!(errs(&format!("{K}print(K(1) <= K(2))\n")), vec!["<= は K と K の組み合わせに使えません"]);
assert_eq!(errs(&format!("{K}a = [K(2)]\na.sort()\nprint(min(a).v, max(a).v)\n")), Vec::<String>::new());
assert_eq!(errs(&format!("{K}print((K(1), 1) < (K(2), 2))\n")), Vec::<String>::new());
assert_eq!(errs(&format!("{K}print((K(1), 1) <= (K(2), 2))\n")), vec!["<= は tuple[K, int] と tuple[K, int] の組み合わせに使えません"]);
assert_eq!(errs(&format!("{K}print(K(1) is K(1), 1 is 1)\n")), vec!["is は int と int の組み合わせに使えません"]);
assert_eq!(errs(&format!("{K}d = {{K(1): 1}}\n")), Vec::<String>::new()); // 同じオブジェクトかどうかで引く
assert_eq!(errs("class E:\n  def __init__(self):\n    self.v = 0\n  def __eq__(self, o):\n    return self.v == o.v\ns = {E()}\n"), vec!["E は辞書のキーや集合の要素にできません"]);
assert_eq!(errs("class E:\n  def __init__(self):\n    self.v = 0\n  def __hash__(self):\n    return \"a\"\n"), vec!["型が合いません：int と str"]);
assert_eq!(errs("class V:\n  def __init__(self, x):\n    self.x = x\n  def __mul__(self, k):\n    return V(self.x * k)\nprint((V(2) * 3).x)\nprint((3 * V(2)).x)\n"), vec!["* は int と V の組み合わせに使えません"]);
```

`tests/programs/class_special.pto`（`# expect: python`）：
- `__lt__` での `sort`・`sorted`（`reverse=True` も。同じ大きさの要素は元の順）、`min`・`max`（同じ大きさなら最初の要素）、`<`・`>`。
- `__eq__` と `__hash__` を書いたクラスを辞書のキーと集合の要素にする、`in`・`count`・`index`、`!=`。
- `__eq__` がいつも False を返すクラスで、`a == a` は False、`[a].count(a)` と `a in [a]` は見つける（Python と同じ）。
- `__eq__` のないクラスの `==`（同じオブジェクトか）、`is`・`is not`、同じオブジェクトかどうかで引く辞書。
- `__add__`・`__sub__`・`__mul__`（int を掛ける）、`v += w`（`v` の元のオブジェクトは変わらない）。
- `__lt__` では同じ大きさで `==` でない2つの `u`、`v` を入れたタプルの `<`・`>`（`(u, 1) < (v, 2)` は False）と、`(K, int)` のタプルのリストの並べ替え。
- 出力はフィールドの値と真偽だけにする。

`tests/errors/`（`.err` の1行目の文言）：
- `class_le.pto`：`K(1) <= K(2)` → `<= は K と K の組み合わせに使えません`、ヒント `class_lt_help()` の文言
- `class_sort_no_lt.pto`：`__lt__` のないクラスのリストの `sort()` → 計画2の sort の文言、ヒント `class_lt_help()` の文言
- `class_eq_unhashable.pto`：`__eq__` だけを書いたクラスを集合に入れる → `E は辞書のキーや集合の要素にできません`、ヒント `class_hash_help()` の文言

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib sema::infer::class`、`cargo test --test programs -- class_special`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: クラスの比べと特殊メソッドを入れる`

---

### Task 6: dataclass と表示

**Files:**
- Modify: `src/sema/infer/{class,expr,iter,func,stmt}.rs`、`src/sema/builtins.rs`、`src/codegen/class.rs`、`src/msg.rs`
- Test: `src/sema/infer/class.rs` のテスト、`tests/programs/{class_dataclass,class_print,class_fields_only}.pto`、`tests/errors/{class_print_no_str,class_print_in_list,dataclass_default_order}.pto`

**Interfaces:**
- Consumes: Task 4・5。
- Produces:
  - dataclass（`ClassRes::dataclass`）を作る呼び出しは、フィールドを順に引数にする。名前つき引数はフィールドの名前で渡す。クラスの直下の既定値は def の既定値と同じく定数だけで（そうでなければ `default_not_const()`）、型注釈と単一化し、呼び出しの位置で埋める。既定値のないフィールドが既定値のあるフィールドの後にあれば、そのフィールドに `dataclass_default_order(name)`。
  - dataclass の `==`（`__eq__` を書かなければ）：判断17。`pt_eq` は `a.same(b) || (各フィールドの、利用者のコードの == と同じ比べ)`。
  - dataclass の `hashable` は、`__hash__` を書いたときだけ true。
  - 表示の規則（`print` の引数、`print(*a)` の要素、`str(x)`、f 文字列の `{x}` に渡した型を、解き終わった後に調べる）：
    - 表示の位置のクラスは、`__str__`・`__repr__` のどちらかがあるか、dataclass なら表示できる。
    - リスト・タプル・辞書・集合の要素と、`__repr__` を書かない dataclass のフィールドの位置のクラスは、`__repr__` があるか dataclass なら表示できる。
    - 表示できなければ `not_printable(ty)`（ty は表示できないクラス）と、表示の位置なら `printable_help()`、それ以外なら `repr_help()`。
    - f 文字列の `{x:書式}` にクラスを渡せば、計画2の `bad_format_spec`。
  - 生成するつなぎ：`pt_repr` は `__repr__` があればそれを呼び、なければ dataclass の `P(x=…, y=…)`（Python と同じく、クラスの名前、フィールドの名前、`pt::repr` の値を `, ` でつなぐ）。`pt_str` は `__str__`、なければ `pt_repr` と同じもの。
  - `KNOWN_MODULES` に `dataclasses` を足す（`from dataclasses import dataclass` を無視する）。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/infer/class.rs` のテストに：

```rust
const S: &str = "@dataclass\nclass S:\n  total: int\n  size: int = 1\n";
assert!(has_types(&format!("{S}a = S(3)\nb = S(size=2, total=1)\nc = a == b\n"), &["a: S", "b: S", "c: bool"]));
assert_eq!(errs(&format!("{S}S()\n")), vec!["S の引数の数が合いません（1 個のところに 0 個）"]); // 計画1の def と同じ数え方
assert_eq!(errs(&format!("{S}S(1, 2, 3)\n")), vec!["S の引数の数が合いません（2 個のところに 3 個）"]);
assert_eq!(errs(&format!("{S}d = {{S(1): 0}}\n")), vec!["S は辞書のキーや集合の要素にできません"]);
assert_eq!(errs("@dataclass\nclass T:\n  a: int = 0\n  b: int\n"), vec![msg::dataclass_default_order("b")]);
assert_eq!(errs("@dataclass\nclass T:\n  a: list[int] = []\n"), vec![msg::default_not_const()]);
assert_eq!(errs(&format!("{S}print(S(1), [S(2)], (S(3), 1), f\"{{S(4)}}\")\n")), Vec::<String>::new());
const R: &str = "class R:\n  def __init__(self):\n    self.v = 1\n  def __str__(self):\n    return \"r\"\n";
assert_eq!(errs(&format!("{R}print(R(), str(R()), f\"{{R()}}\")\n")), Vec::<String>::new());
assert_eq!(errs(&format!("{R}print([R()])\n")), vec!["R は表示できません"]);
assert_eq!(errs("class N:\n  def __init__(self):\n    self.v = 1\nprint(N())\n"), vec!["N は表示できません"]);
assert_eq!(errs(&format!("{R}@dataclass\nclass W:\n  r: R\nprint(W(R()))\n")), vec!["R は表示できません"]);
assert_eq!(errs(&format!("{S}print(f\"{{S(1):>5}}\")\n")), vec![msg::bad_format_spec(">5", "S")]);
```

`tests/programs/`：
- `class_dataclass.pto`（`# expect: python`。`from dataclasses import dataclass` と `@dataclass` を書く）：位置・名前つき・既定値での作り方、`==` と `!=`、`print(s)`、`print([s, t])`、`print((s, 1))`、`print({1: s})`、入れ子の dataclass のフィールド、str のフィールド（引用符）と float のフィールド、メソッドのある dataclass、`__repr__` を書いた dataclass、`__eq__` を書いた dataclass、`__hash__` を書いた dataclass を辞書のキーにする、フィールドの書き換えが共有で見えること、フィールドのない dataclass。
- `class_print.pto`（`# expect: python`）：`__str__` だけのクラスの `print(obj)`・`str(obj)`・`f"{obj}"`、`__repr__` だけのクラスの `print(obj)` と `print([obj])`、両方あるクラスの `print(obj)` と `print([obj])`、`print(*objs)`。
- `class_fields_only.pto` と `.out`：`@dataclass` のないフィールドだけのクラスを、位置で作って `==` と `print` を使う。すべてのフィールドに既定値のあるクラスを `S()` で作り、`S() == S()` も出す（判断3。True）。`.out` は `@dataclass` を足した Python で作る。

`tests/errors/`（`.err` の1行目の文言）：
- `class_print_no_str.pto`：`__str__` も `__repr__` もないクラスの `print(obj)` → `N は表示できません`、ヒント `printable_help()` の文言
- `class_print_in_list.pto`：`__str__` だけのクラスの `print([obj])` → `R は表示できません`、ヒント `repr_help()` の文言
- `dataclass_default_order.pto` → `既定値のないフィールド b は、既定値のあるフィールドより前に書きます`

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib sema::infer::class`、`cargo test --test programs -- class_dataclass class_print class_fields_only`
- [ ] **Step 3: 実装する** — 表示の検査は、計画2の `check_iter_positions` と同じく、解き終わった後に記録した式の型を調べる。
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: dataclass とクラスの表示を入れる`

---

### Task 7: None を変数やフィールドに入れない

**Files:**
- Create: `src/sema/infer/none.rs`
- Modify: `src/sema/infer/{mod,stmt,expr,class}.rs`、`src/sema/infer/tests.rs`、`src/msg.rs`、計画1・2のテストのうち None を変数に入れるもの
- Test: `src/sema/infer/tests.rs`、`tests/errors/none_field.pto`

**Interfaces:**
- Consumes: Task 4 のフィールドの型。
- Produces:
  - 解き終わった後、変数（モジュール・関数・内包表記・無名関数の変数と引数）とフィールドの型を調べる。型が None を含めば（関数の値の型の戻り値の位置を除く）、最初に値を入れた位置（引数なら引数の名前、フィールドならフィールドを作った位置）に `none_value()` とヒント `none_value_help()`。
  - None と別の型を同じ変数やフィールドに入れたとき（`x = None` の後の `x = 1`）は、計画1の `type_change` や型の不一致を出さず、`none_value()` だけを出す（1つの誤りに診断を1つ）。
  - `is` と `is not` の左右のどちらかが None なら `unsupported("is None")` とヒント `none_value_help()`。
  - `print(f())`（f は値を返さない）、`return`、値を返さない関数を文として呼ぶことは、今までどおり書ける。

- [ ] **Step 1: 失敗するテストを書く**

`src/sema/infer/tests.rs` に（計画1の `y: None = None` を許すテストは、これに置き換える）：

```rust
assert_eq!(errs("x = None\n"), vec!["None は変数やフィールドに入れられません"]);
assert_eq!(errs("y: None = None\n"), vec!["None は変数やフィールドに入れられません"]);
assert_eq!(errs("x = None\nx = 1\n"), vec!["None は変数やフィールドに入れられません"]);
assert_eq!(errs("def f(a=None):\n  return 1\nf()\n"), vec!["None は変数やフィールドに入れられません"]);
assert_eq!(errs("def g():\n  pass\nt = (1, g())\n"), vec!["None は変数やフィールドに入れられません"]);
assert_eq!(errs("a = [None] * 3\n"), vec!["None は変数やフィールドに入れられません"]);
assert_eq!(errs("def g():\n  pass\nprint(g())\ng()\n"), Vec::<String>::new());
assert_eq!(errs("x = 1\nprint(x is None)\n"), vec![msg::unsupported("is None")]);
assert_eq!(
    errs("class T:\n  def __init__(self):\n    self.left = None\nt = T()\n"),
    vec!["None は変数やフィールドに入れられません"]
);
```

`tests/errors/none_field.pto`：`__init__` で `self.left = None`、後で `t.left = T()` → `None は変数やフィールドに入れられません`、ヒント `第1段階の potto では、None は値を返さない関数の戻り値としてだけ使えます`。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib sema::infer`
- [ ] **Step 3: 実装する** — 計画1・2のテストとプログラムで None を変数に入れているものは、意図を確かめて書き直すか、このエラーを確かめるテストにする。
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: コミット** — `feat: None を変数やフィールドに入れるとエラーにする`

---

### Task 8: 書き換えないクラスを値の構造体にする

**Files:**
- Create: `src/sema/value_class.rs`
- Modify: `src/sema/mod.rs`、`src/sema/infer/mod.rs`（`check` が `into_checked` の後に `value_classes` を呼んで `ClassInfo::value` を埋める）、`src/codegen/{class,names,mod}.rs`、`docs/measurements.md`
- Test: `src/codegen/tests.rs`、`tests/programs/class_value.pto`

**Interfaces:**
- Consumes: Task 4〜6 の `Checked`。
- Produces:
  - `pub fn value_classes(checked: &Checked, module: &Module) -> Vec<bool>`（クラスの番号ごとに、値の構造体にするか）。判断13の条件を、使うコードの式と型から調べる。
  - 値の構造体のクラスの C++ の型は `c_P`（`struct c_P : pt::ValueObj { … }`）。フィールドは `受け手->a_x` のまま読めるように、`c_P` に `const c_P* operator->() const { return this; }` と、`__init__` の中の書き込みのための `c_P* operator->() { return this; }` を書く。
  - 作る関数は `c_P self{};` に値を入れて返す。`__init__` の self は `c_P&` で受け取る。ほかのメソッドは値で受け取る。
  - つなぎは同じ名前で、`same` を使わない（値の構造体は `is` にも、同じオブジェクトかどうかの比べにも使わないため）。dataclass の `pt_eq` はフィールドの比べだけにする。

- [ ] **Step 1: 失敗するテストを書く**

`src/codegen/tests.rs` に `value_classes`：
- 書き換えない dataclass `S`（モノイド。`op(a, b)` が新しい `S` を返す）→ 出力に `struct c_S : pt::ValueObj` があり、`pt::Obj<c_S>` がない。
- フィールドを書き換えるメソッドを持つ UnionFind → `pt::Obj<c_UnionFind>`。
- 次のそれぞれで、値の構造体にならない（`pt::Obj<…>` が出る）：`__init__` の外の `p.x = 1`、`is` で比べる、`__eq__` のないクラスの `==`、`__eq__` のないクラスを集合に入れる、`__init__` で `self` を関数に渡す、`children: list[Node]` のようにフィールドの型に自分が出てくる。

`tests/programs/class_value.pto`（`# expect: python`）：dataclass `S(total, size)` をモノイドにした、非再帰のセグメント木（大きさは2のべき）。点の更新と区間の和を何度か出す。`S` をタプルに入れて並べ替え（`key=`）、辞書の値にする、`[S(0, 0)] * n` の後に要素を入れ直す。どの出力も Python と同じであること。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --lib codegen`、`cargo test --test programs -- class_value`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`
- [ ] **Step 5: 測る** — 要素 2×10^5 個、問い合わせ 2×10^5 個のセグメント木（`class_value.pto` を大きくしたもの。入力は Python で作る）を、値の構造体にした場合と、`value_classes` をすべて false にした場合で、`potto build` の出力を AtCoder と同じフラグでコンパイルして3回ずつ測り、`docs/measurements.md` に足す。数字はそのまま書く。
- [ ] **Step 6: コミット** — `perf: 書き換えないクラスを値の構造体にする`

---

### Task 9: 仕上げ

**Files:**
- Modify: `README.md`、`docs/measurements.md`、`tests/cli.rs`、`docs/superpowers/plans/2026-12-05-potto-skeleton-carryover.md`

**Interfaces:**
- Consumes: Task 1〜8 のすべて。

- [ ] **Step 1: 提出の大きさのテストを書く** — `tests/cli.rs` の `build_output_fits_atcoder` に、UnionFind と dataclass と値の構造体のクラスを使うプログラムを足す。`potto build` の出力が 512 KiB 未満で、AtCoder と同じフラグで警告なく通ること。
- [ ] **Step 2: 通ることを確かめる** — `cargo test --test cli -- build_output_fits_atcoder`
- [ ] **Step 3: 測る** — 計画2の測り方で、`class_unionfind.pto` の `potto run`（キャッシュが温まった後の、ソースを変えた再実行）を3回測り、`docs/measurements.md` に足す。
- [ ] **Step 4: README を直す** — 使える機能の一覧にクラスを足す。「Python との違い」に、判断1〜4・6〜11・14・15 を利用者向けの言葉で足す。「出力が違うもの」に判断3・12と、dataclass の NaN のフィールド（同じオブジェクトでなければ `==` が False になる。値の構造体では同じオブジェクトでも False）を足す。
- [ ] **Step 5: 持ち越しを直す** — 「計画3」の節を消す。後に回したもの（`d.get(k)` と `None` を持てる型、関数の値をフィールドに入れること、`@dataclass` の引数、継承、クラス変数、`@staticmethod` など、`__radd__`・`__le__`・`__len__` などの特殊メソッド、自分を含む dataclass の表示（Python は `...` を出す。potto はスタックがあふれる））を、入れる計画の節に書く。「設計書との食い違い」から、変数の `None` の項がなくなったことを確かめる。
- [ ] **Step 6: すべてを確かめる** — `cargo test`、`cargo clippy --all-targets -- -D warnings`、`cargo fmt --check`
- [ ] **Step 7: コミット** — `docs: 計画3の測定と README と持ち越しをまとめる`
