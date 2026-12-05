# potto の VSCode 拡張

`.pto` のファイルに色を付けます。今は色付けと、コメント・括弧・インデントの補助だけです。エラーの赤線と補完は、後で `potto lsp` と一緒に入れます。

## 入れ方

```sh
cd editors/vscode
npm install
npm run package
code --install-extension potto-0.1.0.vsix
```

`.pto` を Python として開く設定（`"files.associations": { "*.pto": "python" }`）があれば、消してください。残っていると、こちらの色付けが使われません。

## テスト

```sh
npm test
```

`tests/*.pto` の `#` の行は、すぐ上の行のどこにどの色の種類（スコープ）が付くかを書いたものです。
