# potto

AtCoder 向けに、Python のように書いて C++ に変換する言語です。開発中です。

## インストール

```sh
cargo install --path .
```

`run` には g++ が必要です（なければ「g++ が見つかりません」と出て、終了コード 1）。`build` と `check` は要りません。場所を変えるときは環境変数 `POTTO_CXX` で指定します。

## コマンド

| コマンド | 内容 |
| --- | --- |
| `potto run main.pto` | コンパイルして実行する。入力は標準入力から |
| `potto build main.pto -o submit.cpp` | 提出用の C++ を作る（`-o` を省くと標準出力） |
| `potto check main.pto` | 書き方と型だけを調べる |

| 終了コード | 意味 |
| --- | --- |
| 0 | 成功（`run` は、プログラム自身の終了コード） |
| 1 | 書き方・型の誤り、使い方の誤り、g++ が見つからない（`check` は誤りが1つでもあれば 1） |
| 2 | 内部エラー（potto の不具合。生成した C++ を g++ が通せなかったときは、C++ と g++ の出力を保存する） |

- `run` は、プログラムが終了コードを返せばそれをそのまま返し、シグナルで死んだら 128 + シグナル番号を返します。
- `build` の出力は、先頭が https://github.com/loop0919/potto へのリンクのコメントで、元のソースもコメントとして入ります。
- 最初の `run` は、ヘッダーを事前コンパイルするので数秒かかります。キャッシュ（`~/.cache/potto`。`XDG_CACHE_HOME` があれば `$XDG_CACHE_HOME/potto`）は約 160 MB になります。

## 使える機能

| 分類 | 中身 |
| --- | --- |
| 値 | `int`・`float`・`bool`・`str`・タプル・`list`・`dict`・`set` |
| 書き方 | 内包表記（リスト・辞書・集合）、ジェネレータ式、リストと文字列のスライス、無名関数 `x => e`、f 文字列の書式（`{x:.10f}`・`{n:05d}`・`{n:b}` など）、入れ子の `def`、`global`・`nonlocal`、`del` |
| 組み込み関数 | `print`・`input`・`int`・`float`・`str`・`bool`・`len`・`range`・`abs`・`pow`・`divmod`・`min`・`max`・`ord`・`chr`・`bin`・`exit`・`list`・`tuple`・`set`・`dict`・`sorted`・`sum`・`any`・`all`・`enumerate`・`zip`・`reversed`・`map`・`filter` |
| リストのメソッド | `append`・`pop`・`extend`・`insert`・`remove`・`index`・`count`・`sort`・`reverse`・`copy`・`clear` |
| 辞書のメソッド | `get`・`keys`・`values`・`items`・`pop`・`setdefault`・`copy`・`clear` |
| 集合のメソッド | `add`・`remove`・`discard`・`copy`・`clear`（演算子 `\|`・`&`・`-`・`^` も） |
| 文字列のメソッド | `split`・`join`・`strip`・`lstrip`・`rstrip`・`replace`・`count`・`find`・`rfind`・`index`・`startswith`・`endswith`・`upper`・`lower`・`isdigit`・`isalpha`・`isupper`・`islower`・`zfill`・`ljust`・`rjust`・`center` |
| 並べ替え | `sort`・`sorted` の `key=`・`reverse=`、`min`・`max` の `key=` |
| クラス | `class`、`__init__`、メソッド、`@dataclass`（引数なし）、特殊メソッド `__eq__`・`__hash__`・`__lt__`・`__str__`・`__repr__`・`__add__`・`__sub__`・`__mul__`、`is` |
| 入力 | `input()`、`input:` のブロック（下の「Python との違い」） |

## Python との違い

### 書き方

- `for`・`while` の本体と `if` の枝で作った変数は、その中でしか使えません。ただし、`else` まである `if` のすべての枝で代入した変数は、`if` の後でも使えます。
- 無名関数は `lambda x: e` ではなく `x => e` と書きます。
- 条件式は `a if c else b` ではなく `if c: a else: b` と書きます。
- `range(1, =n)` のように `=` を付けると、終わりの値も含みます。
- `input:` のブロックに `n, m: int` のように書くと、空白で区切った入力を読めます。1行分だけなら `input: s: str` と1行で書けます。
- `input:` に `a: [int; n]` と書くと、n 個読んでリストにします。`(int, str)` でタプルも読めます。
- `[int; n]` の n は、その行を読む前に1回だけ計算します。n が負なら空のリストです。
- `x: int` のような値のない型注釈は、ループの中には書けません。

### 型

- `int` は 64 ビットです。桁あふれは `run` だけが検出します（`build` では検出しません）。
- 関数の引数と戻り値の型は、関数ごとに1つに決まります。1つの関数を `f(1)` と `f("a")` のように違う型で呼ぶとエラーです。
- 無名関数と入れ子の `def` も同じです。
- 違う型で呼べる関数の書き方は、後の計画で入れます。

### 値の使い方

- `map`・`filter`・`zip`・`enumerate`・`reversed`・`range`・`d.keys()`・`d.values()`・`d.items()` は、`for`、`list(...)` や `sum(...)` などの引数、`print(*...)`、`in`、分解（`n, m = map(int, input().split())`）にそのまま使います。
- ジェネレータ式は、`list`・`tuple`・`set`・`dict`・`sorted`・`sum`・`min`・`max`・`any`・`all`・`str.join`・`list.extend` の引数と、`print(*(...))` にだけ書けます。
- どちらも、変数に入れるとエラーです。何度も使うなら `list(...)` で包みます。
- `sorted(x for x in a, reverse=True)` のように、ジェネレータ式をほかの引数と並べるときは `( )` で囲みます（Python と同じ）。
- 関数の値（無名関数、`def` の名前、`int` などの組み込み関数の名前）は、引数に渡すか、一度だけ代入する変数に入れて使います。
- 関数の値は、リストに入れること、`return` で返すこと、`def` の中から `global`・`nonlocal` の変数に入れることはできません。

### クラス

- `None` は、変数・引数・フィールドに入れられません。値を返さない関数の戻り値を、そのまま `print` に渡すことはできます。
- `d.get(k)` は、既定値を書かないと使えないままです。`x is None` は「まだ対応していません」です。
- `@dataclass` は引数なし（`@dataclass` と `@dataclass()`）だけです。`@dataclass(order=True)` と、`__init__` を書いたクラスへの `@dataclass` は「まだ対応していません」です。
- `__init__` は、どの道でもすべてのフィールドに値を入れます。値を入れる前に `self.x` を読むことと、すべてのフィールドに値を入れる前に `self` をそのまま使うこと（メソッドを呼ぶ、引数に渡す）は、エラーです。Python では、その道に進んだときだけ AttributeError になります。
- 書ける特殊メソッドは `__init__`・`__eq__`・`__hash__`・`__lt__`・`__str__`・`__repr__`・`__add__`・`__sub__`・`__mul__` だけです。`__gt__`・`__le__`・`__len__`・`__bool__` などは「まだ対応していません」です。
  - `__eq__` と `__lt__` の other はそのクラスの型、戻り値は bool です。`__hash__` は int、`__str__` と `__repr__` は str を返します。
- 大小の比べは `<` と `>`、並べ替え、`min`、`max` で使えます。`<=` と `>=` はエラーです。
- `__radd__` はありません。`1 + v` はエラーです。`v += w` は `v = v + w` と同じです。
- `is` と `is not` は、同じクラスのオブジェクトどうしにだけ使えます。
- 使うメソッドは名前で決めます。使うコードに `.名前` が出てくるものだけを生成します。
  - 使わないクラスとメソッドは、「型が決まりません」も出しません。
  - `a.append(1)` のように、組み込みの型と同じ名前のメソッドを書くと、使わないメソッドも使うことになります。
- `__add__`・`__sub__`・`__mul__` は、使うコードに `+`・`-`・`*`（`+=` などを含む）があれば使います。
- `if obj:` は、いつも True です。
- クラスの名前は、呼んで作ることと型注釈にだけ使えます。`C.x`、`f = C`、`map(C, a)` は「まだ対応していません」、`C = 1` はエラーです。
- `class A()` と `class A(object)` は `class A` と同じです。
- メソッドと同じ名前のフィールドと、`self` への代入は、エラーです。メソッドを書き直すと、関数と同じくエラーです。
- クラスの型の変数を、値を入れる前に読むと、`potto run` は `オブジェクトを入れる前の変数を使いました` で止まることがあります。書き換えないクラスでは止まらず、フィールドが 0 の値のオブジェクトになります（int・str の変数と同じ）。`build` では調べません。

### 出力が違うもの

- `str` の `len`・添字・`for` は、1バイトずつ数えます（日本語の文字は1文字が数バイト）。
- `upper`・`lower`・`isdigit`・`isalpha` などが文字として扱うのは ASCII だけです。
- str の幅と精度（f 文字列の `{s:>5}`・`{s:.3}`、`ljust`・`rjust`・`center`・`zfill`）も、バイトで数えます。
- 集合は、入れた順に回り、その順で表示します。
- `a | b` は a の順の後に b にだけある要素、`a & b` と `a - b` は a の順、`a ^ b` は a にだけある要素の後に b にだけある要素です。
- 空の float のリストの `sum` は `0.0` です（Python は `0`）。
- `__init__` がなく、クラスの直下にフィールドがあるクラスは、`@dataclass` がなくても、メソッドがあっても dataclass です。
  - 既定値（`size: int = 1`）があっても同じです。`C(1)` は、`n: int` とメソッドだけのクラスでも作れます。Python は TypeError です。
  - Python では `@dataclass` がないと、`S() == S()` は False（同じオブジェクトかどうかの比べ）です。potto は True です。比べで違いが出るのは `==`・`!=`・`in`・`count`・`index`・`remove` です。
  - 表示も違います。Python は `<__main__.S object at 0x…>` と出し、potto は `S(size=1)` と出します（`print`・`str`・f 文字列と、リストなどの中）。
- 特殊メソッドを呼ぶ回数と順は、Python と違うことがあります。並べ替えは C++ の安定な並べ替え、辞書はキーの探し方が違います。
  - 特殊メソッドの中で出力したり値を書き換えたりするプログラムは、出力が違いえます。
  - `__eq__`・`__lt__`・`__hash__` が、そのとき探している・並べ替えているリスト・辞書・集合を書き換えると、出力が違うだけでなく、プログラムが異常終了することがあります。
  - `__lt__` が一貫しない（いつも True を返すなど）ときも、出力が違いえます。
- dataclass の NaN のフィールドは、Python と比べ方が違います。
  - Python は、同じオブジェクトなら先に True にします。potto の dataclass は、フィールドを順に比べます。同じオブジェクトでなければ、`==` は False です。
  - 書き換えない dataclass は、同じオブジェクトでも、フィールドを順に比べることがあります。NaN のフィールドがあると、`a == a` が False になり、`in`・`count`・辞書と集合の探索が同じオブジェクトを見つけられないことがあります。
- NaN（`float("nan")`）を入れたリスト・タプル・辞書は、値だけで比べます。
  - `x = float("nan")`、`a = [x]` のとき、`a == a` と `x in a` は False、`a.count(x)` は 0 です。`a.index(x)` は止まります。
  - Python は先に同じものかを見るので、True、True、1、0 です。

### エラーになるもの

Python では実行したときのエラーを、potto はコンパイルのときに出します。

- 内包表記で、後の `for` で値が入る変数を、それより前の `if` などで使う（`[x for x in a if y > 0 for y in b]`）。
- 入れ子の `def` を、その `def` 文より前で使う。
- 入れ子の `def` が使う外側の関数の変数に値が入る前に、その `def` を使う（`def g(): return x` の後、`x = 1` より前に `g()` を呼ぶ）。

Python では通りますが、potto ではエラーになります。

- `d.get(k)` と既定値を書かずに使う。`d.get(k, 0)` のように書きます。
- 内包表記の `for` で `a[i]` に入れる（`[0 for a[i] in b]`）。
- `ljust`・`rjust`・`center` の詰め文字に、ASCII でない文字を使う（実行したときに止まります）。
- f 文字列の次の書式。
  - float に、型を書かずに精度だけを書く（`{x:.3}`）。
  - bool に書式を書く（`{b:>5}`）。
  - 型 `n`・`c` と、`z` を書く。
  - str の幅の前に `0` を書く（`{s:05}`）。
  - ASCII でない詰め文字を書く（`{s:★>5}`）。

## justfile の例

```just
pto:
    potto run main.pto < input.txt > output.txt

sub:
    potto build main.pto -o submit.cpp && powershell.exe -NoProfile -Command "Get-Content -Raw -Encoding UTF8 '$(wslpath -w submit.cpp)' | Set-Clipboard"
```

`sub` は WSL 用です。提出用のコードをクリップボードに送ります。

## VSCode

`editors/vscode` に、`.pto` に色を付ける拡張があります。入れ方は [editors/vscode/README.md](editors/vscode/README.md) にあります。

## まだできないこと

以下は後の計画で対応します。

- `collections`・`heapq`・`bisect`・`math`・`itertools` などのライブラリ、`INF`
- `input = sys.stdin.readline`
- `zip(*a)` などの `*` による展開（`print(*a)` は使えます）
- スライスへの代入（`a[l:r] = b`）、タプルのスライス、クラスのオブジェクト以外への `is`
- `map(str.lower, a)` のように、メソッドを値として使うこと
- `for` などでのジェネレータ式
- 入れ子の `def` から、後で定義する入れ子の `def` を使うこと

## ライセンス

CC0 1.0
