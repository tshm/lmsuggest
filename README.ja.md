# lmsuggest

[English](README.md) | 日本語

Zshで入力中のコマンドの続きを、直前のコマンドとその出力、終了ステータス、作業ディレクトリ、過去の履歴から予測するLinux向けのPoCです。履歴にない引数も補えます。

| 直前の操作 | 入力 | 補完後の例 |
|---|---|---|
| `ssh user@staging` が失敗 | `ssh-copy-id ` | `ssh-copy-id user@staging` |
| 同じ接続先からログアウト | `ssh ` | `ssh user@staging` |
| `ls` の結果が `src/` と `README.md` | `cd ` | `cd src/` |
| 所有するディレクトリに検索権限がなく `cd private` が失敗 | `chmod ` | `chmod u+x private` |

候補は入力の右側に薄く表示されます。採用しても実行されません。通常のTab補完はそのまま使えます。

## インストール

Linux、Zsh 5.9以降が必要です。Rust 1.89以降とCコンパイラはソースからビルドする場合のみ必要です。**LLMなしで使い始められます。**

### curlでインストール

`curl` と `sha256sum` が必要です。`llama-server` のダウンロードやソースアーカイブからのビルドには `tar` と `gzip` も必要です。[インストールスクリプト](install.sh)を確認してから実行してください。

```sh
curl -fsSL https://raw.githubusercontent.com/tshm/lmsuggest/main/install.sh | sh
```

`main` のCIが公開したLinux用バイナリ（x86-64またはARM64）をダウンロードし、SHA-256を検証して、既定では `$HOME/.cargo/bin` にインストールします。手元のリポジトリで `./install.sh` を実行しても同じバイナリが入ります。`.zshrc` は変更しません。

ローカルLLMも有効にするには、次のように実行します。

```sh
curl -fsSL https://raw.githubusercontent.com/tshm/lmsuggest/main/install.sh | sh -s -- --with-llm
```

`LMSUGGEST_LLAMA_SERVER`、`PATH`、Cargoの `bin` ディレクトリにある `llama-server` は再利用します。見つからなければ、x86-64またはARM64のLinux向けCPU版をチェックサム検証後に `lmsuggest` と同じ場所にインストールします。配布バイナリが動かない環境では、Unixドメインソケット対応のビルドを `LMSUGGEST_LLAMA_SERVER` で指定してください。

`--with-llm` は既存のGGUFを `LMSUGGEST_MODEL` で指定していない場合に、既定モデルをダウンロードして検証します。稼働中のデーモンを停止するので、新しいターミナルで起動し直してください。`LMSUGGEST_MODEL` や `LMSUGGEST_LLAMA_SERVER` を使う場合は、インストーラーの実行前とZshの初期化前に `export` してください。

ソースからビルドする場合は、保存した `install.sh` に信頼できる `.tar.gz` のURL（`https://` または `file:///`）を指定できます。アーカイブはGitHubと同じく、最上位のディレクトリ直下に `Cargo.toml` がある形式にしてください。

### 手元のソースからインストール

リポジトリのルートで実行します。

```sh
cargo install --path . --locked
```

### 更新

`lmsuggest update` で、実行したバイナリを `main` の最新のLinux版に更新します。ソースからビルドした場合も、SHA-256を検証した配布バイナリに置き換わります。すでに最新版ならデーモンは停止しません。更新した場合はデーモンが停止するので、新しいターミナルを開いてください。モデルと `llama-server` は変更しません。

### Zshで有効にする

`lmsuggest` のインストール先（通常は `$HOME/.cargo/bin`）を `PATH` に追加します。`zsh-autosuggestions` を使っている場合は無効にし、`~/.zshrc` の先頭に次の行を追加してください。

```zsh
eval "$(lmsuggest init zsh)"
```

新しいターミナルを開くと、常駐プロセスと端末出力を取得するPTYが自動で起動します。試すには、ディレクトリが1つだけある場所で `ls` を実行し、`cd` と空白を入力してください。

## 操作

| キー | 動作 |
|---|---|
| `→` | 候補全体を採用 |
| `Ctrl+→` | 次の単語まで採用 |
| `Ctrl+X` → `Ctrl+N` | 同点時は最初の候補を表示、以降は次の候補に切り替え |
| `Esc` | 候補を破棄 |
| `Ctrl+X` → `Ctrl+E` | 候補の出典と処理時間を表示 |

首位が同点のときは自動表示しません。入力を続けて候補を絞るか、切り替えキーで選べます。Tab 補完はそのまま使えます。

### 直前の引数を引き継ぐ

同じプロジェクトで `vim a.py` → `python a.py`、`vim b.py` → `python b.py` と成功すると、`vim c.py` の後に `python ` と入力したとき、未実行の `python c.py` も提案します。異なる値で2回以上一致し、矛盾のない引数位置だけを使います。提案を採用・修正した実行からは学びません。LLM や統計の有効化は不要です。

学習対象はデーモンがメモリ内に保持する直近256組の操作です。`lmsuggest clear` またはデーモンの終了でリセットされます。

### 一覧出力の列から補完する

`mycli list` の `ID NAME` に `841 api` があり、続けて `mycli logs 841` を実行したとします。同じシェル・プロジェクトで別の ID でも同じ操作が成功すると、次の一覧が `927 worker` なら `mycli logs ` に `927` を提案します。列順が変わっても列名で探し、複数の候補は `Ctrl+X` → `Ctrl+N` で選べます。

PTY が取得した、見出し付きで列数が揃った空白区切りの表が対象です。値が複数箇所にある例や提案を採用した操作からは学びません。列がなければ古い値で補わず、一覧コマンドを再実行することもありません。対応関係はメモリ内だけに保持し、一時停止・`clear`・シェル終了で破棄します。

### 順位や非表示の理由を調べる

候補を確認したら、必要に応じて `Ctrl+U` で入力行を消し、同じ Zsh で `lmsuggest why` を実行します。直近の予測について、上位3件の出典と点数、履歴頻度・プロジェクト一致・直前のコマンドからの遷移・失敗・採否による加減点を表示します。候補なしと首位同点による自動表示の抑制も区別します。

説明にはコマンドや端末出力を含めず、候補を切替順の番号で示します。説明はシェルごとにメモリ内だけに保持し、一時停止・`clear`・シェル終了時に破棄します。統計の有効化は不要です。

## 個人の作業パターン

`git switch feature/login` → `cargo test login` を手入力し、`payment` でも同様に成功すると、`feature/search` に切り替えた後に `cargo test search` を提案できます。異なる値の後続例で従来の予測より改善した場合だけ使います。全体採用後に `git log` → `git log --oneline` のように長いオプションを追加したり、引数を変えずにツールを変更したりする修正も、同じ修正が繰り返し成功すると優先します。表示だけでは却下とせず、個人パターンの採用では再学習しません。

`lmsuggest patterns` で現在のプロジェクトの仮登録・有効な規則を確認し、`lmsuggest forget-patterns` で履歴を残して削除できます。規則はデーモンのメモリ内だけに保持し、時間とともに重みを下げ、確認から30日で失効します。`lmsuggest clear` でも削除します。`eval` の `context` と `personal` で時系列比較できます。履歴だけでは修正を復元できないため、実際の採用率や採用後の修正率（`edit_rate`）は統計を有効にして `stats` で確認してください。

## ローカルLLMを使う（任意）

[後続入力の予測に使うモデル](https://huggingface.co/arxhr007/lxask)は [lxask](https://github.com/arxhr007/lxask) の量子化済みGGUFです。履歴やルールで候補がない場合だけ自動推論します。`Ctrl+X` → `Ctrl+L` で追加候補を要求し、`Ctrl+X` → `Ctrl+N` で切り替えられます。表示中の候補を上書きせず、同点・安全上の抑制・学習済みの列指定を迂回しません。入力変更や一時停止で推論をキャンセルします。

`lmsuggest eval --synthetic --llm --next-ms 500` でモデルなし・従来方式・候補なし時のみの方式を比較できます。次のキー入力までの時間は仮定値で、既定は500ミリ秒です。

`lmsuggest check-llm` で共有デーモンを通して実際に推論し、所要時間を表示します。必要ならデーモンを起動し、モデルを読み込みます。応答が得られない場合は終了コードが非ゼロになります。固定のテスト入力を使い、履歴は参照・変更しません。

1. Unixドメインソケット対応の [llama.cpp](https://github.com/ggml-org/llama.cpp) の `llama-server` を `PATH` に置きます。CPUで使う場合は[実行環境に合わせたビルド手順](docs/poc-spec.md#model-and-data-handling)を推奨します。
2. 次のコマンドでモデル（約986 MB）をダウンロードし、SHA-256を検証します。既存のGGUFを使う場合はダウンロードせず、`LMSUGGEST_MODEL` にファイルの絶対パスを指定します。

   ```sh
   lmsuggest download
   ```

3. `lmsuggest stop` を実行し、新しいターミナルを開きます。

`llama-server` が `PATH` にない場合は、`~/.zshrc` の初期化行より前で実行ファイルを指定します。`lmsuggest` と同じディレクトリに置くだけでは検出されません。

```zsh
export LMSUGGEST_LLAMA_SERVER="/absolute/path/to/llama-server"
eval "$(lmsuggest init zsh)"
```

## 履歴で予測を比較する

```sh
lmsuggest eval ./history.zsh
lmsuggest eval --synthetic
lmsuggest eval --synthetic --llm
```

明示的に指定した Zsh 履歴を時系列で再生し、各行を予測した後にだけメモリ内の履歴に加えます。コマンドは実行せず、普段の履歴 DB や統計は変更しません。シェル側の除外設定は再現できないため、機密情報を除いたファイルを使ってください。`--synthetic` は終了ステータスや一覧出力を含む合成例です。ローカルモデルを比較に含めるには、どちらの入力でも `--llm` を付けます。

`top1` は自動表示の一致、`top3` は手動切替を含む上位3件の一致、`shown` は自動表示率、`wrong` は誤表示数です。`saved_keys` は切替・採用コストを引いた推定削減打鍵数、`llm_only` は他の3方式で正解できなかった追加正解数です。[再生条件と集計方法](docs/poc-evaluation.md#chronological-replay)を参照してください。実際の採用率は `stats` で確認できます。

## 実利用統計（オプトイン）

`.zshrc` の `lmsuggest init zsh` より前に `export LMSUGGEST_STATS=1` を設定し、新しいシェルで `lmsuggest stats` を実行します。出典別の採用率は、全体採用と部分採用の合計を実際の表示回数で割った値です。再描画や同じ候補への巡回は重複計上せず、Esc だけを却下とします。

`saved` は挿入文字数から採用・却下ごとに1打鍵、切替ごとに2打鍵を引いた推定値です。採用後の修正コストは含みません。中央値と p95 は予測要求（手動切替時はキー操作）から Zsh が候補を表示するまでのミリ秒です。`edited` は採用後の修正回数で、部分採用した後の続きの入力は含みません。

設定を外すと新しいシェルから表示回数や遅延の計測を停止します。統計が無効でも、予測履歴では手入力と提案由来の実行を区別します。採用した提案は頻度・遷移に加点せず、修正後の実行は頻度の重みを下げ、遷移には加点しません。取り込み履歴や従来の未記録分は由来不明です。`lmsuggest clear` で履歴と統計を削除できます。

## プライバシーと履歴

予測処理は端末内で完結します。初回接続時には原則としてZshの履歴を取り込み、予測用のコマンド履歴と統計を `${XDG_STATE_HOME:-$HOME/.local/state}/lmsuggest` に保存します。端末の生の出力や未実行の入力は永続化しません。

**機密情報を扱う前に `lmsuggest-pause` を実行してください。** 自動除外だけですべての秘密を検出することはできません。一時停止してもZsh自身の履歴保存は続きます。

| コマンド | 動作 |
|---|---|
| `lmsuggest-pause` / `lmsuggest-resume` | 現在のシェルで収集と予測を停止／再開 |
| `lmsuggest clear` | 予測用の履歴と統計を削除。Zshの履歴は残す |
| `lmsuggest stop` | 同じユーザーのシェルで共有する常駐プロセスを停止 |

端末出力を取得したくない場合は、初期化行より前に `export LMSUGGEST_NO_PTY=1` を追加してください。

## 性能と検証

Ryzen 7 PRO 8840U（WSL2、CPUのみ）で、同じモデルを使った13例の推論時間の中央値は、汎用版で5,048ms、CPU最適化版への切り替えで674ms、さらにアプリ側の最適化で544msでした。これは入力から高速候補が表示されるまでの時間とは別の測定です。

- [評価結果・テストの再現手順](docs/poc-evaluation.md)
- [設定・収集範囲・予測の仕様](docs/poc-spec.md)
- [用語集](GLOSSARY.md)
