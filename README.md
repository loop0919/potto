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

## Python との違い

- `for`・`while` の本体と `if` の枝で作った変数は、その中でしか使えません。ただし、`else` まである `if` のすべての枝で代入した変数は、`if` の後でも使えます。
- 無名関数は `lambda x: e` ではなく `x => e` と書きます（まだ使えません）。
- 条件式は `a if c else b` ではなく `if c: a else: b` と書きます。
- `input:` のブロックに `n, m: int` のように書くと、空白で区切った入力を読めます。1行分だけなら `input: s: str` と1行で書けます。
- `range(1, =n)` のように `=` を付けると、終わりの値も含みます。
- `int` は 64 ビットです。桁あふれは `run` だけが検出します（`build` では検出しません）。
- `str` の `len`・添字・`for` は、1バイトずつ数えます（日本語の文字は1文字が数バイト）。
- `x: int` のような値のない型注釈は、ループの中には書けません。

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

- リスト・辞書・集合、内包表記、無名関数（`x => e`）、f 文字列、スライス、class
- `collections`・`heapq` などのライブラリ、`math`
- `input = sys.stdin.readline`

## ライセンス

CC0 1.0
