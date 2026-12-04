# potto

AtCoder 向けに、Python のように書いて C++ に変換する言語です。開発中です。

## インストール

```sh
cargo install --path .
```

`run` には g++ が必要です。場所を変えるときは環境変数 `POTTO_CXX` で指定します。

## コマンド

| コマンド | 内容 |
| --- | --- |
| `potto run main.pto` | コンパイルして実行する。入力は標準入力から |
| `potto build main.pto -o submit.cpp` | 提出用の C++ を作る（`-o` を省くと標準出力） |
| `potto check main.pto` | 書き方と型だけを調べる |

- 終了コード：0 は成功、1 は失敗（書き方の誤り、実行時エラー、使い方の誤り）。
- `build` の出力は、先頭が https://github.com/loop0919/potto へのリンクのコメントで、元のソースもコメントとして入ります。

## justfile の例

```just
pto:
    potto run main.pto < input.txt > output.txt

sub:
    potto build main.pto -o submit.cpp && powershell.exe -NoProfile -Command "Get-Content -Raw -Encoding UTF8 '$(wslpath -w submit.cpp)' | Set-Clipboard"
```

WSL で提出用のコードをクリップボードに送るには、次のように書きます。

```sh
potto build main.pto -o submit.cpp && powershell.exe -NoProfile -Command "Get-Content -Raw -Encoding UTF8 '$(wslpath -w submit.cpp)' | Set-Clipboard"
```

## まだできないこと

以下は後の計画で対応します。

- リスト・辞書・集合、内包表記、lambda、f 文字列、スライス、class
- `collections`・`heapq` などのライブラリ、`math`
- `input = sys.stdin.readline`

## ライセンス

CC0 1.0
