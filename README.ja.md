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

コマンド一覧は `lmsuggest --help`、使用例は `lmsuggest eval --help`、`lmsuggest learn --help`、`lmsuggest adapter --help` で確認できます。ヘルプ表示ではデーモンを起動せず、予測データにもアクセスしません。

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

新しいターミナルを開くと常駐プロセスが起動します。tmux・Herdr・Kitty・WezTerm では起動時に一度だけペインの読み取り可否を調べます。PTY を重ねないので、実行中のコマンドや作業ディレクトリに応じたタイトルの自動更新を妨げません。その他の端末では既定で PTY を使います。

ペインの読み取りには `timeout` と各端末の CLI が必要です。Kitty ではテキストの読み取りが許可されたローカルのリモート制御用ソケット、WezTerm ではローカルの Unix ソケットを使います。権限やタイトル、既存の tmux パイプは変更しません。読み取れない場合も、端末出力以外の情報で提案を続けます。

試すには、ディレクトリが1つだけある場所で `ls` を実行し、`cd` と空白を入力してください。

### 設定を確認する

確認したい Zsh で `lmsuggest doctor` を直接実行すると、各機能のインストール状況・稼働状況・有効設定を表示します。デーモンの起動、モデルの読み込み、履歴の参照は行いません。`-` は該当なし、デーモンの `enabled` はこのシェルで自動起動するかを示します。一時停止中も接続は維持しますが、提案・出力の取得・統計の記録は止まります。

LLM 関連の行では、現在の環境のファイルと、稼働中のデーモンが起動時に推論を有効にしたかを確認できます。デーモン停止中は次回起動時の設定を示します。`llama-server` は必要なときだけ起動するため、有効でも停止していることがあります。実際の推論は `lmsuggest check-llm` で確認できます。

## 操作

| キー | 動作 |
|---|---|
| `→` | 候補全体を採用 |
| `Ctrl+→` | 次の単語まで採用 |
| `Ctrl+X` → `Ctrl+N` | 同点時は最初の候補を表示、以降は次の候補に切り替え |
| `Esc` | 候補を破棄 |
| `Ctrl+X` → `Ctrl+E` | 候補の出典と処理時間を表示 |

首位が同点のときは自動表示しません。入力を続けて候補を絞るか、切り替えキーで選べます。Tab 補完はそのまま使えます。

`git switch ` と `git checkout ` は、サブディレクトリやリンク済み worktree でも、階層付き・パック済みのローカルブランチを補完します。同点の場合は接頭辞で絞り込めます。
いずれかの worktree で使用中のブランチは除外し、同じディレクトリで最近切り替えに成功したブランチを優先します。サブディレクトリでの `git add` は porcelain v1 のパスを現在地基準に変換し、短形式で対象が曖昧な場合は提案しません。

`cd` と `git add` は入力済みの引用符や空白のエスケープを保ちます。`Ctrl+→` は引用・エスケープした空白を含む引数を1つだけ採用し、実行しません。

`git status` または `git st` の直後に同じディレクトリで `git add ` と入力すると、取得した出力から先頭の未ステージの変更または未追跡のパスを提案します。`Ctrl+X` → `Ctrl+N` で `git add .` や別のパスに切り替えられます。

### 直前の引数を引き継ぐ

同じプロジェクトで `vim a.py` → `python a.py`、`vim b.py` → `python b.py` と成功すると、`vim c.py` の後に `python ` と入力したとき、未実行の `python c.py` も提案します。異なる値で2回以上一致し、矛盾のない引数位置だけを使います。提案を採用・修正した実行からは学びません。LLM や統計の有効化は不要です。

`vim`・`vi`・`nvim`・`nano`・`emacs` は、ファイル名を1つ指定した手入力の成功時だけ、次のコマンドへの引き継ぎに使います。エディター画面は取得せず、個人モデルの学習対象にも含めません。

学習対象はデーモンがメモリ内に保持する直近256組の操作です。`lmsuggest clear` またはデーモンの終了でリセットされます。

### コマンド出力と次の引数の関係を学習する

`mycli list` の `ID NAME` に `841 api` があり、続けて `mycli logs 841` を実行したとします。別の ID でも同じ操作が成功すると、次の一覧に `927 worker` があれば `mycli logs ` に `927` を提案します。列順が変わっても列名で探します。表以外でも `job: 841` や `job=841` のようにラベルのある行から学習できます。

同じシェル・ディレクトリで連続して手入力し、両方とも成功した操作が対象です。値が複数箇所にある例、出力が不完全な例、提案の採用や修正からは学びません。異なる値で2回以上確認できると、直前の出力から対応する値を優先します。たとえば `git st` の後に `??` のファイルを選び続けると未追跡ファイルを優先します。複数のパスがあるときに異なる一覧で `git add .` を選ぶと、1件のときとは別に `.` の優先度が上がります。

プロジェクト・出力元のコマンド・入力先の引数位置ごとに直近8例を使います。履歴DBには出力のラベルや値そのものではなく、照合用のハッシュを記録します。出力元を再実行することはありません。対応関係は再起動後も有効です。`lmsuggest patterns` で確認、`lmsuggest forget-patterns` でこのプロジェクトのパターンを削除、`lmsuggest clear` で履歴・統計も含めて全件削除できます。

### 順位や非表示の理由を調べる

候補を確認したら、必要に応じて `Ctrl+U` で入力行を消し、同じ Zsh で `lmsuggest why` を実行します。直近の予測について、上位3件の出典と点数、履歴頻度・プロジェクト一致・直前のコマンドからの遷移・失敗・採否による加減点を表示します。候補なしと首位同点による自動表示の抑制も区別します。

遷移の加点は直近2回の成功のうち古い方から、採否の重みは最後の明示的な判断から、30日ごとに半減します（端数はゼロ方向に丸めます）。時刻不明の記録はこの加減点に使いません。

説明にはコマンドや端末出力を含めず、候補を切替順の番号で示します。説明はシェルごとにメモリ内だけに保持し、一時停止・`clear`・シェル終了時に破棄します。統計の有効化は不要です。

## 個人の作業パターン

`rules` では `src/login.py` から `tests/test_login.py` へのような、相対ディレクトリ・固定接頭辞・接尾辞を組み合わせた変換にも対応します。元の名前を一意に特定できない例や、絶対パス・親への移動は使いません。

`LMSUGGEST_WORK=rules` は手入力で成功した操作からローカルChatMLモデルに拡張子置換を推定させます。別の例で高速予測を改善した規則だけを使います。`eval --synthetic --work rules --llm` で比較できます。

`LMSUGGEST_WORK=task` は同じシェルで異なる対象について2回成功した手入力の系列から作業の再開を学びます。たとえばビルド後にログ確認を挟み、いつもの確認を一部省いても現在の対象のテストに戻れます。`git add` 後に `pwd`・`date`・`whoami` を2回まで挟む場合も対象です。失敗・未知の操作・一時停止で現在の目的を解除します。`eval --synthetic --work task` で従来のGit規則と比較できます。

デーモン起動前に `LMSUGGEST_VECTORS` でローカルの単語ベクトルを指定します。UTF-8、16MiB以下、ヘッダーなし、各行は操作名と同一次元の実数列を空白区切りにします。`LMSUGGEST_WORK=embedding` は単一操作、`sequence` は操作順に並べたベクトル、`both` は両方で照合します。ツール・引数の形・操作順・終了状態を固定し、対応する各操作のコサイン類似度が0.9以上なら再利用します。未登録語は完全一致が必要です。読込失敗時も構造検索を継続し、自動取得や埋め込み索引の永続化は行いません。

`lmsuggest eval --synthetic --work compare` で同じ系列を4方式で比較します。得失は `structure` 比、`search_ns` は読込を除く累積検索時間、`index_bytes`・`vector_bytes` は終了時の確保容量から見積もったメモリ量（RSSではありません）。実際の利用は `embedding_used` と `lmsuggest why` で確認できます。

`export LMSUGGEST_WORK=structure` を初期化前に指定すると、同じシェル・プロジェクトの手入力から操作と終了状態、最後の引数の型が合う例を探します。4方式とも直前の最大4操作も照合します。異なる2例で確認した続きは、途中に確認操作を挟んでも、現在の引数やこのシェルで得た出力の対応列から補います。列が欠けたときは古いIDで補わず非表示にします。直前の操作との組と複数操作の系列を各256件まで保持し、一時停止・全消去・終了で破棄します。無効にするには `LMSUGGEST_WORK` を解除します。`lmsuggest eval --synthetic --work structure` で直前の操作のみを使う方式と比較できます（通常履歴は入力由来が不明）。

`lmsuggest learn patterns on` に同意した後に確認したファイル名変換と複数操作の系列だけ、プロジェクト別に端末内で再利用できます。既定は保存しません。照合用ハッシュと数字を含まない固定のひな型だけを保存し、例の値・出力・保留中の仮説・作業中の目的は保存しません。現在のシェルに一致する実行が必要で、手入力の反例で停止します。`lmsuggest patterns` で一覧、`lmsuggest why` で理由を確認できます。`lmsuggest forget-patterns` は現在のプロジェクトだけ、`lmsuggest learn patterns off` は同意を撤回して全プロジェクトの保存規則を削除します。`lmsuggest clear` は履歴・同意も消去します。

`git switch feature/login` → `cargo test login` を手入力し、`payment` でも同様に成功すると、`feature/search` に切り替えた後に `cargo test search` を提案できます。異なる値の後続例で従来の予測より改善した場合だけ使います。全体採用後に `git log` → `git log --oneline` のように長いオプションを追加したり、引数を変えずにツールを変更したりする修正も、同じ修正が繰り返し成功すると優先します。表示だけでは却下とせず、個人パターンの採用では再学習しません。

出力と引数の対応関係とは異なり、これらのコマンドの変換規則はデーモンのメモリ内だけに保持し、時間とともに重みを下げ、確認から30日で失効します。`eval` の `context` と `personal` で時系列比較できます。履歴だけでは修正を復元できないため、実際の採用率や採用後の修正率（`edit_rate`）は統計を有効にして `stats` で確認してください。`stats` の `personal` には出力から学習した選好も含まれます。

## ローカルLLMを使う（任意）

共有モデルでは明示要求と最新の入力を優先します。規則探索や評価が中断されることがあります。中断された評価はシェルの操作を止めて再実行してください。

`eval --synthetic --select --lookahead-ms 500` は次の単語境界を予測できた場合の先行時間を仮定して比較します。検証したChatMLモデルを使う場合のみ `export LMSUGGEST_SELECT=1` で次の単語境界に向けた候補選択を有効化できます。個人版による並べ替え後の候補から選び、初回表示時に入力・文脈・候補順が一致した場合だけモデルの選択を優先します。統計では `selected` に分類します。

`export LMSUGGEST_LOOKAHEAD=1` でシェルごとに先読みを有効化できます。コマンド終了後の空き時間に推論し、入力が一致して高速候補がない場合に再利用します。空行の自動表示は増えません。推論回数と消費電力が増える場合があります。統計を有効にすると `lookahead` 行で再利用の結果を確認できます。

`lmsuggest eval --synthetic --llm --lookahead-ms 800` では入力開始まで800msあると仮定し、通常の条件付き推論と比較します。`not_ready` は入力開始に間に合わなかった件数、`timely_gained` は次の編集までに増えた先頭正解数です。実際の採用率ではありません。

既定の [terllm v5 Q4_K_M](https://huggingface.co/partum/terllm/tree/main/v5) は入力途中で履歴やルールに候補がないときに自動推論し、各トークンの確信度が0.8以上の部分を単語単位で提案します。空行では高速予測のみを使います。`Ctrl+X` → `Ctrl+L` で追加候補を要求し、`Ctrl+X` → `Ctrl+N` で切り替えられます。表示中の候補を上書きせず、同点・安全上の抑制・学習済みの列指定を迂回しません。入力変更や一時停止で推論をキャンセルします。

lxask から移行するには `lmsuggest download` を実行してデーモンを再起動します。`LMSUGGEST_MODEL` を指定した場合はそちらが優先され、ファイル名が `terllm-` で始まれば専用形式、それ以外は従来の ChatML 形式を使います。

`lmsuggest eval --synthetic --llm --next-ms 500` でモデルなし・従来方式・候補なし時のみの方式を比較できます。次のキー入力までの時間は仮定値で、既定は500ミリ秒です。

`lmsuggest check-llm` で共有デーモンを通して実際に推論し、所要時間を表示します。必要ならデーモンを起動し、モデルを読み込みます。応答が得られない場合は終了コードが非ゼロになります。固定のテスト入力を使い、履歴は参照・変更しません。
対話入力の推論が優先され、診断が中断された場合も終了コードは非ゼロになります。`lmsuggest stop` は推論の完了を待たず、実行中・待機中の処理を取り消します。

1. Unixドメインソケット対応の [llama.cpp](https://github.com/ggml-org/llama.cpp) の `llama-server` を `PATH` に置きます。CPUで使う場合は[実行環境に合わせたビルド手順](docs/poc-spec.md#model-and-data-handling)を推奨します。
2. 次のコマンドでモデル（約105 MB）をダウンロードし、SHA-256を検証します。既存のGGUFを使う場合はダウンロードせず、`LMSUGGEST_MODEL` にファイルの絶対パスを指定します。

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
lmsuggest learn lora on    # 以降の実行が対象。統計とは別の同意
# LMSUGGEST_BASE に学習許可のあるローカル Transformers ディレクトリを指定。未指定なら履歴順位を学習
lmsuggest eval --lora      # オフライン学習と比較。自動適用なし
lmsuggest eval --lora --unseen  # ローカルの Transformers 基盤が必要。未見の値・組み合わせを比較するだけで、版は保存しない
lmsuggest adapter list     # 基盤・互換性・評価・現行版と前版（0 は無効）
lmsuggest adapter use 1    # 互換性のある合格版のみ明示指定
lmsuggest adapter disable  # adapter rollback で直前の状態に戻す
lmsuggest learn lora off   # 同意撤回と学習例・個人版の削除
lmsuggest learn preferences on  # 明示的な選好比較に別途同意
lmsuggest eval --preferences    # 軽量ランキングをオフライン比較
lmsuggest eval --dpo            # 同じ選好例で比較。両基準を上回った版だけ明示選択可能
lmsuggest learn preferences off # 同意撤回・比較例を消去
lmsuggest eval ./history.zsh
lmsuggest eval --challenge dev   # 条件付き生成の固定開発集合。モデル不要
lmsuggest eval --challenge test --llm  # 起動済みモデルと高速予測を未使用集合で比較
lmsuggest eval --corpus          # synthetic-copy-v1。起動済みのローカルモデルは --llm で比較
lmsuggest eval --corpus --distill copy.json   # 合成例の蒸留実験。新規ファイルのみ
lmsuggest eval --corpus v2 --distill workflow.json  # 操作とIDを学習し、int8変換後に再読込
lmsuggest eval --corpus v2 --student workflow.json  # 固定した未見系列で再評価。自動適用なし
lmsuggest eval --combined 800 750 --next-ms 500  # ChatML起動時。入力前・選択先行・次の編集までの仮定値（ms）で5方式を比較
lmsuggest eval --lookahead-study 800 --next-ms 500 # ローカルモデルで先読みの不使用理由と期限内の効果を比較
lmsuggest stats --lookahead                       # 統計と先読みを有効にした実行中のシェルのみ。保存なし
lmsuggest eval --selection-study dev 750          # ChatMLの選択と棄権を比較。最終評価は test
lmsuggest eval --corpus --student copy.json
lmsuggest eval --synthetic
lmsuggest eval --synthetic --llm
lmsuggest eval --synthetic --select
```

[challenge-v1 の結果と再現手順](docs/poc-evaluation.md#conditional-generation-challenge-v1)：次の入力まで500msと仮定した固定11例で、terllm v5 による推定削減打鍵は高速予測のみより3打鍵増えました。候補があると生成しないため、誤表示3件は残りました。

`--llm` は起動済みの互換デーモンにのみ接続します。停止中なら評価前に `lmsuggest start` を実行してください。評価自体はデーモンの起動・更新を行いません。

`--select` 単独では生成せず、ChatMLモデルによる候補選択を比較します。`ABSTAIN` は自動表示のみ抑制します。生成専用の terllm、停止中、無効な回答、期限切れでは元の順位を維持します。`--llm` を併用すると、安全な候補がない場合に生成を試みます。`eval --synthetic --work structure --select --llm` では作業検索後の候補から選択し、同じ時系列で併用効果を比較します。実際のシェル表示には反映しません。

改善した版は、保存した重みと評価用の候補を使って隔離したZshでも検証します。`adapter list` で機材、初回・以降の表示時間、キー入力の追加遅延を確認できます。未測定の版や、この検証に対応していない旧版は有効化できません。

`--llm` では高速予測 `personal` に対する `personal+llm` の追加正解 `gained` と失った正解 `lost` を入力ごとに数えます。履歴の末尾 N 件だけを評価するには `--holdout N`。次の編集までの時間は既定で仮の500msです。`--edit-ms-file FILE` で時系列順の全対象イベントに1行ずつミリ秒を指定できます。`NA` は未測定、`pending` は導入判断保留です。

明示的に指定した Zsh 履歴を時系列で再生し、各行を予測した後にだけメモリ内の履歴に加えます。コマンドは実行せず、普段の履歴 DB や統計は変更しません。シェル側の除外設定は再現できないため、機密情報を除いたファイルを使ってください。`--synthetic` は終了ステータスや一覧出力を含む合成例です。ローカルモデルを比較に含めるには、どちらの入力でも `--llm` を付けます。

`top1` は自動表示の一致、`top3` は手動切替を含む上位3件の一致、`shown` は自動表示率、`wrong` は誤表示数です。`saved_keys` は切替・採用コストを引いた推定削減打鍵数、`llm_only` は他の3方式で正解できなかった追加正解数です。[再生条件と集計方法](docs/poc-evaluation.md#chronological-replay)を参照してください。実際の採用率は `stats` で確認できます。

## 実利用統計（オプトイン）

作業モードの末尾の `:structure` は埋め込みの代わりに構造一致を使う場合を示します。

`lmsuggest stats --config` は、表示に使ったモデル・適用したアダプター版・シェルの作業モード・設定別に、採用率、修正コスト、純削減打鍵、p95 を比較します。モデルIDはモデル種別とファイル属性のハッシュで、パスや内容は保存しません。コピーや置換でIDが変わる場合があります。無効は `disabled`、有効でもその表示に関与しなかった場合は `unused`、不明は `unknown`、旧記録は別集計です。20件未満は標本不足です。作業内容の違いにも注意してください。

`.zshrc` の `lmsuggest init zsh` より前に `export LMSUGGEST_STATS=1` を設定し、新しいシェルで `lmsuggest stats` を実行します。出典別の採用率は、全体採用と部分採用の合計を実際の表示回数で割った値です。再描画や同じ候補への巡回は重複計上せず、Esc だけを却下とします。

`lmsuggest stats --periods` はUTC日別・設定別の端末内集計です。初期化前に `unset LMSUGGEST_LOOKAHEAD LMSUGGEST_SELECT` とした対照期間と、片方または両方を `1` にした新しいシェルでの期間を比較します。モデル・アダプター・作業モードを揃え、代替候補を含む表示あたりの純削減打鍵と修正数を比べます。表示20件未満はp95の標本不足とし、それ以上でも作業内容の偏りに注意してください。欠測日・旧版・同意なしの期間は未測定です。合成評価とは区別します。

`saved` は挿入文字数から採用・却下ごとに1打鍵、切替ごとに2打鍵を引いた推定値です。採用後の修正コストは含みません。中央値と p95 は予測要求（手動切替時はキー操作）から Zsh が候補を表示するまでのミリ秒です。`edited` は採用後の修正回数で、部分採用した後の続きの入力は含みません。

`measured` は修正計測開始後の表示数です。この範囲での `saved` から修正コスト `correction` と破棄した行の採用文字数を引いた値が `net_saved` です。旧記録しかない場合は `NA`。採用時と次の採用直前または実行時の文字列から共通の先頭・末尾を除き、削除＋挿入の文字数を推定します。単語採用後の単純な追記は無料。貼り付けも文字単位（UTF-8環境で日本語も1文字1打鍵）、途中で戻した編集やカーソル移動は数えません。打鍵列や修正前の入力は保存しません。

設定を外すと新しいシェルから表示回数や遅延の計測を停止します。統計が無効でも、予測履歴では手入力と提案由来の実行を区別します。採用した提案は頻度・遷移に加点せず、修正後の実行は頻度の重みを下げ、遷移には加点しません。取り込み履歴や従来の未記録分は由来不明です。`lmsuggest clear` で履歴と統計を削除できます。

## プライバシーと履歴

ローカルモデルに渡す出力を含め、直近の実行文脈は同じ Git worktree 内（Git 管理外では同じディレクトリ内）に限定します。この範囲では別シェルの実行結果も候補に使います。通常のコマンド履歴はプロジェクトをまたいで利用できます。

各 Zsh は表示・巡回・採用の前に、完成候補をそのシェルの `HISTORY_IGNORE` と `LMSUGGEST_PRIVATE_COMMANDS` で絞り込みます。既存履歴は削除しません。

予測処理は端末内で完結します。初回接続時には原則としてZshの履歴を取り込み、予測用のコマンド履歴と統計を `${XDG_STATE_HOME:-$HOME/.local/state}/lmsuggest` に保存します。端末の生の出力や未実行の入力は永続化しません。

**機密情報を扱う前に `lmsuggest-pause` を実行してください。** 自動除外だけですべての秘密を検出することはできません。一時停止してもZsh自身の履歴保存は続きます。

| コマンド | 動作 |
|---|---|
| `lmsuggest-pause` / `lmsuggest-resume` | 現在のシェルで収集と予測を停止／再開 |
| `lmsuggest clear` | 予測用の履歴と統計を削除。Zshの履歴は残す。デーモンが消去前に開始を受け付けたコマンドは、後から終了しても記録しない |
| `lmsuggest stop` | 同じユーザーのシェルで共有する常駐プロセスを停止 |

ペインから取得する場合、対象コマンドの実行前後に過去の表示も含む画面をローカルで読み取ります。実行中に保持するのは境界の照合用ハッシュと長さだけです。境界が一意に一致したときだけ、その後の新しい行を予測に渡します。画面の消去やスクロール、同じコマンドの繰り返しで取得できないことがあります。

すべての端末出力の取得を無効にするには、初期化行より前に `export LMSUGGEST_NO_PTY=1` を追加してください。`0` で PTY を強制できますが、タイトルに実行中のコマンドや作業ディレクトリが反映されなくなることがあります。未設定なら自動選択です。

## 性能と検証

Ryzen 7 PRO 8840U（WSL2、CPUのみ）で、同じモデルを使った13例の推論時間の中央値は、汎用版で5,048ms、CPU最適化版への切り替えで674ms、さらにアプリ側の最適化で544msでした。これは入力から高速候補が表示されるまでの時間とは別の測定です。

### Core i5-12600H（NixOS、Zsh 5.9、リリースビルド）

**LLM推論**：`llama-server` b12977（CPUのみ）と `lxask-round4-Q4_K_M.gguf` で同じ13例を測定しました。モデル起動を含む初回は2,090ms、全例の中央値は455msで、8例が500ms以内でした。Ryzenでの測定とは推論エンジンのビルドも異なります。

正解のある10例で先頭候補が一致したのは、履歴検索のみで1例、文脈と履歴で10例でした。LLMを加えても正解数は変わらず、候補を出すべきでない残り3例でも提案はありませんでした。

**高速候補の表示**：LLMを無効にし、`inventory show ` をまとめて入力してから `worker-8fb9` が表示されるまでを各条件で20回測定しました。

| Zshの設定 | 中央値 | p95 |
|---|---:|---:|
| ハイライトなし | 1.24ms | 1.42ms |
| `fast-syntax-highlighting` | 2.82ms | 3.00ms |
| `zsh-syntax-highlighting` 0.8.0 | 6.50ms | 6.96ms |

全条件でp95は目標の30ms以内でした。

- [評価結果・テストの再現手順](docs/poc-evaluation.md)
- [設定・収集範囲・予測の仕様](docs/poc-spec.md)
- [用語集](GLOSSARY.md)

## Inspired by

- [zsh-autosuggestions](https://github.com/zsh-users/zsh-autosuggestions) — 入力中のコマンドの右側に候補を薄く表示し、`→` で採用する操作に着想を得ました。
- [terllm](https://github.com/partum55/terllm) — 既定の補完モデルと確信度による表示判定。
- [lxask](https://github.com/arxhr007/lxask) — 初期のローカルコマンド生成モデル。

ほかのシェル予測ツールとの比較は[関連プロジェクトと研究](docs/related-work.md)をご覧ください。
