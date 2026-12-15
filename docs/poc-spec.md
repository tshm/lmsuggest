# lmsuggest — Zsh用の入力予測

Zshで次に入力する内容を作業の流れから予測する。履歴にないコマンドでも、直近の実行結果から接続先やディレクトリ名などを補えることを重視する。用語は[用語集](../GLOSSARY.md)、合否の判定方法は[評価計画](poc-evaluation.md)を参照。

## 導入と起動

Linux、Zsh 5.9以降、Rust 1.89以降とCコンパイラが必要。SQLiteはビルド時に組み込む。リポジトリのルートで次を実行し、インストール先をPATHに追加する。

```sh
cargo install --path . --locked
```

対話用の `.zshrc` の先頭、他の初期化処理より前に次の1行を置く。

```zsh
eval "$(lmsuggest init zsh)"
```

- Rustでユーザー単位の常駐プロセス、PTY中継、予測、SQLite連携を実装する。Zsh側は起動、実行前後の通知、入力取得、表示とキー操作に絞る。
- 常駐プロセスとPTYは自動で起動する。PTY配下の対話Zshも[起動時に `.zshrc` を読む](https://zsh.sourceforge.io/Doc/Release/Files.html#Startup_002fShutdown-Files)ため、再ラップを防ぎ、初期化行より後ろのユーザー設定を一度だけ実行する。
- PTYは設定で無効化できる。PTYなしでも端末出力以外の手がかりで予測する。起動に失敗しても通常のZshで作業を続けられ、障害時も入力や実行を妨げない。
- zsh-autosuggestionsの代替として使う。通常のTab補完、zsh-syntax-highlighting、既存のプロンプトテーマを維持する。

`LMSUGGEST_NO_PTY=1` を初期化行より前に設定すると、シェルをラップしない。予測データの既定の保存先は `${XDG_STATE_HOME:-$HOME/.local/state}/lmsuggest`。変更する場合は `LMSUGGEST_HOME` に自分専用の絶対パスを指定してエクスポートする。

## 操作

| 操作 | キーまたはコマンド |
|---|---|
| 全体を採用／次の単語まで採用 | `→` / `Ctrl+→` |
| 候補を切り替える／破棄する | `Ctrl+X Ctrl+N` / `Esc` |
| 表示中の候補の根拠と処理時間を見る | `Ctrl+X Ctrl+E` |
| このシェルで収集・予測を止める／再開する | `lmsuggest-pause` / `lmsuggest-resume` |
| 予測用履歴・学習統計を削除する | `lmsuggest clear` |
| 常駐プロセスを停止する | `lmsuggest stop` |

初回の接続時だけ既存の `$HISTFILE` を候補に取り込む。`HISTORY_IGNORE` または `LMSUGGEST_PRIVATE_COMMANDS` が設定されていれば初回取り込みを省く。以後は再起動・履歴削除後も履歴ファイルを読み直さない。`lmsuggest-pause` はZsh自身の履歴保存を止めない。

機密作業の前には一時停止する。除外するコマンド名は `LMSUGGEST_PRIVATE_COMMANDS='名前1 名前2'` のように列挙できる。先頭スペースや既知の機密パターンによる除外だけで、任意の出力中の秘密をすべて検出することはできない。単一PTYでは、許可したコマンドの実行中に別のジョブから流れ込んだ出力も混ざり得る。

## 入力と予測

空行ではコマンド行全体、入力途中ではその続きを1件だけ薄く表示する。入力済みの文字列は訂正しない。根拠が弱ければ表示しない。右矢印で全体、Ctrl+右矢印で単語単位を採用し、Escで破棄する。別候補はTabとは別の操作で選ぶ。採用と実行は分ける。

[候補生成](adr/0002-independent-predictor.md)には履歴、頻出ルール、文脈エンティティと非同期のローカル推論を使う。[作業中の文脈](adr/0003-context-and-learning.md)を普段の習慣より優先する。コマンド終了時から先読みし、入力が変わらない間は表示中の候補を勝手に差し替えない。[表示と安全上の制約](adr/0005-stable-suggestions.md)は候補の生成元を問わず適用する。

予測根拠は通常は表示しない。明示的に求められたときだけ、候補の出典、現行セッションとの関係、何件前の操作か、処理時間を確認できるようにする。説明用に生の入出力をログに残さない。

## モデルとデータの扱い

LLMは任意。Unixドメインソケットに対応した llama.cpp の `llama-server` をPATHに置くか、`LMSUGGEST_LLAMA_SERVER` に実行ファイルの絶対パスを設定する。次のコマンドで [lxaskのGGUF](https://huggingface.co/arxhr007/lxask)（約986 MB）を取得し、SHA-256を照合する。

```sh
lmsuggest download
```

既存のGGUFを使う場合はダウンロードせず、`LMSUGGEST_MODEL` に絶対パスを設定してエクスポートする。初期化より前に設定し、起動済みなら `lmsuggest stop` 後に新しいZshを開く。モデルファイルは全セッションで共有し、30分使われなければ解放する。

CPUで使う場合は、実行するマシンの命令セットに対応した `llama-server` を選ぶ。汎用ビルドで遅い場合は、[llama.cpp](https://github.com/ggml-org/llama.cpp) のソースディレクトリで次を実行する。`GGML_NATIVE=ON` で作ったバイナリは別のCPUに配布しない。

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DGGML_NATIVE=ON -DLLAMA_BUILD_UI=OFF
cmake --build build --target llama-server -j 8
export LMSUGGEST_LLAMA_SERVER="$PWD/build/bin/llama-server"
```

スレッド数とGPUへの割り当ては llama.cpp の自動選択を使う。CPUだけで動かす場合は `export LLAMA_ARG_N_GPU_LAYERS=0`、生成スレッド数を指定する場合は `export LLAMA_ARG_THREADS=4` のように、デーモン起動前に設定する。

- 本体とモデルを別配布する。モデルのダウンロードは明示的な操作でのみ行い、手元のGGUFファイルも指定できる。最初の評価対象はlxaskの既存モデルとする。モデル未導入時や推論障害時にも、履歴・ルール・文脈エンティティから補完する。
- [端末出力の収集範囲](adr/0004-terminal-capture.md)を制限し、先頭スペース付きの入力と一時停止中の入力は予測要求を出す前に除外する。SSH接続先の操作や出力は収集しない。
- [予測用の履歴](adr/0006-user-daemon-and-history.md)はシェル履歴から分け、ユーザーが削除できるようにする。生の出力と未実行の入力は永続化しない。
- PoCの推論は[端末内で完結](adr/0001-local-inference-for-poc.md)する。匿名化後のリモートAPI利用と専用モデルの追加学習はPoC後の検討事項とする。
