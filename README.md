# lmsuggest

English | [日本語](README.ja.md)

lmsuggest suggests the rest of your command as you type in Zsh. It uses your previous command, its output and exit status, your working directory, and shell history. That means it can suggest arguments you've never typed before. **No LLM required.**

| What just happened | You type | Suggested command |
|---|---|---|
| `ssh user@staging` failed | `ssh-copy-id ` | `ssh-copy-id user@staging` |
| You logged out of the same host | `ssh ` | `ssh user@staging` |
| `ls` listed `src/` and `README.md` | `cd ` | `cd src/` |
| `cd private` failed because you lack search permission on a directory you own | `chmod ` | `chmod u+x private` |

Suggestions appear in faint text after the cursor. Press `→` to accept a suggestion without running it. Tab completion still works as usual.

Run `lmsuggest --help` for the command list, or `lmsuggest eval --help`, `lmsuggest learn --help` and `lmsuggest adapter --help` for examples. Help does not start the daemon or touch prediction data.

## Install

This Linux proof of concept requires Zsh 5.9 or later. Only source builds require Rust 1.89 or later and a C compiler.

### With curl

You'll need `curl` and `sha256sum`. Downloading `llama-server` or building from a source archive also requires `tar` and `gzip`. Review the [install script](install.sh) before running it:

```sh
curl -fsSL https://raw.githubusercontent.com/tshm/lmsuggest/main/install.sh | sh
```

The script downloads the Linux x86-64 or ARM64 binary published by CI for `main`, verifies its SHA-256 checksum, and installs it in `$HOME/.cargo/bin` by default. It doesn't edit `.zshrc`. Running `./install.sh` from a checkout installs the same binary.

If `lmsuggest` is already installed, add the local LLM **without reinstalling lmsuggest**:

```sh
lmsuggest install-llm
```

For a fresh install with the local LLM, run:

```sh
curl -fsSL https://raw.githubusercontent.com/tshm/lmsuggest/main/install.sh | sh -s -- --with-llm
```

Both commands reuse `LMSUGGEST_LLAMA_SERVER`, a `llama-server` on `PATH`, or one already in Cargo’s `bin` directory. Otherwise, on x86-64 or ARM64 Linux they install a checksum-verified llama.cpp CPU build in Cargo’s `bin` directory (normally `~/.cargo/bin`). Make sure that directory is on `PATH`. If that build cannot run on your distribution, point `LMSUGGEST_LLAMA_SERVER` to a compatible build with Unix domain socket support.

Unless `LMSUGGEST_MODEL` points to a GGUF file, both commands verify the default model and download it if missing or corrupt. After setup they stop the daemon. Open a new terminal and run `lmsuggest check-llm` to test inference. If you use `LMSUGGEST_MODEL` or `LMSUGGEST_LLAMA_SERVER`, export them before installation and before initializing lmsuggest in Zsh.

To build from source instead, save `install.sh` and pass it a trusted `.tar.gz` URL (`https://` or `file:///`). Like a GitHub source archive, it must contain a single top-level directory with `Cargo.toml` directly inside it.

### From a local checkout

Run this from the repository root:

```sh
cargo install --path . --locked
```

### Update

Run `lmsuggest update` to replace the executable you invoked with the latest SHA-256-verified Linux binary from `main`, even if you originally built it from source. If it's already current, the daemon keeps running. Otherwise, the update stops the daemon. Open a new terminal to use the new build. The model and `llama-server` are unchanged.

## Enable in Zsh

Make sure the installation directory (usually `$HOME/.cargo/bin`) is on your `PATH`. Disable `zsh-autosuggestions` if you use it. Both plugins display suggestions in the same place, and lmsuggest warns at startup if it detects a conflict.

Add this line at the top of `~/.zshrc`:

```zsh
eval "$(lmsuggest init zsh)"
```

Open a new terminal. Zsh starts the background service and checks once for native pane access in tmux, Herdr, Kitty and WezTerm. This keeps automatic titles and foreground process detection working without a nested pseudoterminal (PTY). Other terminals use the PTY wrapper by default.

Native capture requires `timeout` and the terminal's CLI. Herdr Desktop uses `hc` (Herdr Core); the Herdr TUI uses `herdr`. Kitty needs an existing local remote-control socket with permission to read text; WezTerm needs its local Unix socket. lmsuggest doesn't change permissions, titles or existing tmux pipes. If access is unavailable, suggestions continue without terminal output.

**Try it:** In a directory with exactly one subdirectory, run `ls`. Then type `cd` followed by a space. You should see the subdirectory name after the cursor.

### Check your setup

Run `lmsuggest doctor` directly in the Zsh you want to check. It reports installed components, what's running, and what's enabled, without starting the daemon, loading the model, or reading history. `-` means not applicable. The daemon's **enabled** column means this shell initializes it. A paused shell stays connected but stops suggestions, capture, and statistics.

For native panes, `startup` reports the initial access check. `last_read` starts as `unmeasured`; a failed read shows `failed` until a successful read shows `ok` or `no-output-or-boundary` (readable, but no usable output). The diagnostic keeps no command or screen text.

The LLM rows check files in your current environment and report whether the running daemon enabled inference at startup. If stopped, they show what a new daemon would enable. An enabled `llama-server` can be idle: it starts on demand. Use `lmsuggest check-llm` to test inference.

## Keyboard shortcuts

| Keys | Action |
|---|---|
| `→` | Accept the entire suggestion |
| `Ctrl+→` | Accept the next word |
| `Ctrl+X` then `Ctrl+N` | Reveal the first suggestion in a tie, or cycle to the next suggestion |
| `Esc` | Dismiss the suggestion |
| `Ctrl+X` then `Ctrl+E` | Show the suggestion's source and processing time |

When the top suggestions tie, nothing appears automatically. Type more to narrow the choices or use the cycle shortcut. Tab completion is unchanged.

After a successful `build` or `package` operation reports one archive with `Artifact written to …` or `Artifact: …`, `tar -tf ` and `unzip -l ` can complete its path in the same directory. The archive must exist inside that directory.
When no history or context match survives shell exclusions, a unique prefix of at least two letters can complete a read-only Git subcommand, such as `git sta` → `git status`. The same exclusions apply to the fallback.
`git switch ` and `git checkout ` complete local branches, including packed and nested names, from subdirectories and linked worktrees. Narrow ambiguous names by typing a prefix.
Branches in use by any worktree are skipped. Recent successful switches in the same directory take priority. In subdirectories, `git add` converts porcelain v1 and v2 paths to local paths and skips ambiguous short output. For `git status --porcelain=v2`, only unstaged changes to ordinary files and untracked paths are used, not rename or conflict records.

`cd` and `git add` preserve typed quotes and escaped spaces. `Ctrl+→` accepts one shell argument, including spaces inside it, without executing the command.

After `git status` or `git st`, type `git add ` in the same directory. With captured status output, lmsuggest offers the first modified or untracked path. Cycle to `git add .` or another path with `Ctrl+X` then `Ctrl+N`.

`git add` recognizes English and Japanese long status output. Short and porcelain v1 paths can end in a literal colon.

Command names reflect alias and `PATH` changes at the next prompt. Run `rehash` after adding or removing executables in an existing directory. Only names, not alias definitions or `PATH` values, are shared with the daemon for completion.

After `ssh -p 2222 -l alice staging uptime`, typing `ssh-copy-id ` can complete `-p 2222 alice@staging`. Remote commands are not carried over.

### Reuse an argument from the previous command

After `vim a.py` → `python a.py` and `vim b.py` → `python b.py` succeed in the same project, typing `python ` after `vim c.py` can suggest `c.py`. The same positions must match for at least two distinct values without conflicting examples. Neither accepted nor edited suggestions teach a rule. No model or statistics opt-in is needed.
File arguments preserve the quotes or space escapes you have already started. Shell expansions are not transferred.

A successful manually typed `vim`, `vi`, `nvim`, `nano` or `emacs` invocation with one filename can supply that argument only. Editor screens are not captured and these invocations do not train personal models.

The daemon keeps the last 256 eligible pairs in memory. `lmsuggest clear` or stopping the daemon resets them.

### Learn arguments from command output

Once a JSON field is learned, unrelated fields can be missing, nested or null. Each record must contain the learned key exactly once with a safe value. Incomplete output suppresses the mapping. Type a prefix to narrow distinct values or use `Ctrl+X` then `Ctrl+N` to reveal ties.

If `mycli list` prints `ID NAME` and `841 api`, then you run `mycli logs 841`, repeat this successfully with a different ID. For a new row `927 worker`, typing `mycli logs ` can now suggest `927`. Columns are matched by name even if reordered. Labeled lines such as `job: 841` and `job=841` work too. The producer is never rerun.

Each example needs two successful, manually typed commands in succession in the same shell and directory. Ambiguous matches, incomplete captures and suggestion-assisted commands don't teach a mapping. After two distinct examples, matching values in the latest output take priority. For instance, choosing `??` paths after `git st` can put untracked files first. Choosing `git add .` on different multi-path listings can make `.` the first choice for multiple paths without doing so for a single path.

The last eight examples per project, source command and target prefix count. The history database stores fingerprints of output labels and examples, not raw output. Mappings survive shell and daemon restarts. Use `lmsuggest patterns` to inspect them, `lmsuggest forget-patterns` to reset this project's patterns, or `lmsuggest clear` to also delete history and statistics.

### After a failed command

In the same directory, a recent failure can complete a missing executable after `which ` or `command -v `, or a corrected Cargo subcommand from a matching diagnostic. For missing Python imports, only known distribution names are suggested after you type the full `python -m pip show ` or `python -m pip install ` operation. Diagnostics never supply a shell command to execute.

### Personal patterns

After manually running `git switch feature/login` → `cargo test login` and repeating with `payment`, switching to `feature/search` can suggest `cargo test search`. The second distinct success must beat the previous predictor. A repeated correction to a fully accepted suggestion (adding a long flag such as `git log` → `git log --oneline`, or changing the tool with identical arguments) can also promote the corrected command. Merely displaying or accepting a personal suggestion never confirms a pattern.

Unlike output mappings, these command transformations live only in daemon memory, lose weight with age and expire after 30 days without confirmation. Compare `context` with `personal` in `eval`; plain history cannot reconstruct edits. With statistics enabled, `personal` in `stats` includes learned output preferences and `edit_rate` is edits per acceptance.

### Explain the last prediction

Clear the input line with `Ctrl+U` if needed, then run `lmsuggest why` directly in the same Zsh. It distinguishes a tie from no eligible candidates and lists up to three choices in cycling order. History scores show weighted frequency, project match, successful transitions from the previous command, failure penalties and feedback.

Every 30 days the transition bonus and feedback weight halve, rounding toward zero. Transitions use the second most recent successful repetition; feedback uses the last explicit decision. Undated records contribute neither bonus nor penalty.

Explanations use numbers instead of command text and never include terminal output. They live in memory for this shell only and are discarded on pause, `clear` or shell exit. Statistics need not be enabled.

## Use a local LLM (optional)

Run `lmsuggest check-llm` to test inference through the shared daemon. It starts the daemon and loads the model if needed, reports inference time, and exits nonzero if no completion arrives. The fixed test prompt doesn't use or change your history.
Interactive inference can interrupt this check, which then exits nonzero. `lmsuggest stop` cancels active and queued inference instead of waiting for completion.

Automatic inference runs only when history and rules have no suggestion. Press `Ctrl+X` then `Ctrl+L` to request an alternative, then `Ctrl+X` then `Ctrl+N` to cycle. A reply never replaces a visible suggestion. Ties, safety filters and learned columns cannot be overridden. Editing or pausing cancels pending inference.

The default is [terllm v5 Q4_K_M](https://huggingface.co/partum/terllm/tree/main/v5). It continues typed input, keeping only whole words above the 0.8 token confidence threshold. Empty prompts use the fast predictor only. When upgrading from lxask, run `lmsuggest download` and restart the daemon. `LMSUGGEST_MODEL` overrides the default: filenames starting with `terllm-` use the shell completion format; others use ChatML as before.

Run `lmsuggest install-llm` for automatic setup, or install manually:

1. Put [llama.cpp](https://github.com/ggml-org/llama.cpp)'s `llama-server` on your `PATH`. It must support Unix domain sockets. For CPU inference, see the [hardware-specific build instructions](docs/poc-spec.md#model-and-data-handling).
2. Run the following command to download the model (about 105 MB) and verify its SHA-256 checksum. If you already have a GGUF file, skip the download and set `LMSUGGEST_MODEL` to its absolute path before initializing lmsuggest.

   ```sh
   lmsuggest download
   ```

3. Run `lmsuggest stop`, then open a new terminal.

If `llama-server` isn't on your `PATH`, specify its location before the initialization line in `~/.zshrc`. Putting it next to `lmsuggest` alone isn't enough.

```zsh
export LMSUGGEST_LLAMA_SERVER="/absolute/path/to/llama-server"
eval "$(lmsuggest init zsh)"
```

## Compare predictions on a history file

Filename rules also support fixed relative directories, prefixes and suffixes, such as `src/login.py` to `tests/test_login.py`. Absolute, parent-traversing and ambiguous mappings are excluded.
`LMSUGGEST_WORK=rules` asks the local ChatML model to infer extension replacements from successful typed pairs. A different example must beat the fast prediction before activation. Compare via `eval --synthetic --work rules --llm`.

`LMSUGGEST_WORK=task` learns resumptions from two successful, manually typed sequences with different targets in this shell. For example, after a build, a familiar log check can lead back to testing the current target even if another usual check was skipped. It also resumes commit preparation after `git add` and up to two `pwd`, `date` or `whoami` commands. Failures, unexpected operations or pausing end the current task. Compare with the fixed Git rule using `eval --synthetic --work task`.


Set `LMSUGGEST_VECTORS` before daemon startup to a local UTF-8 file (≤16 MiB, one verb followed by equal-width space-separated floating point coordinates per line, no header). `LMSUGGEST_WORK=embedding` adds single-verb matching, `sequence` matches ordered sequences of verb vectors, and `both` enables both. Each corresponding verb must have cosine similarity ≥0.9; tools, argument patterns, order and statuses must still agree. Unknown words require exact matches. Unavailable vectors leave structure search intact. No download or persistent embedding index.

`lmsuggest eval --synthetic --work compare` compares all four modes against `structure` on the same events. `search_ns` is cumulative lookup time excluding vector loading. `index_bytes` and `vector_bytes` estimate final in-memory data from allocated capacities, not process RSS. Check `embedding_used` and `lmsuggest why` to distinguish actual matches from fallback.

Set `LMSUGGEST_WORK=structure` before initialization to retrieve similar operations by project, status and argument shape. All four retrieval modes match sequences of up to four prior typed commands. Two different targets must confirm the same continuation. The target comes from a current argument or a matching field in this shell's output, even after an intervening check. A missing field suppresses suggestions rather than falling back to an old ID. Up to 256 pairs and 256 sequences stay in this shell until pause, clear or exit. Unset `LMSUGGEST_WORK` to disable. Compare with the single-step predictor using `lmsuggest eval --synthetic --work structure`; ordinary history lacks input provenance.

`lmsuggest learn patterns on` opts in to saving newly confirmed filename and multi-step templates locally per project. Only trigger fingerprints and fixed templates without digits are saved, not samples, output, pending rules or current tasks. A matching execution in this shell is still required. A conflicting typed example invalidates the rule. Inspect with `lmsuggest patterns` and `lmsuggest why`. `lmsuggest forget-patterns` removes this project's patterns; `lmsuggest learn patterns off` revokes consent and deletes saved templates everywhere. `lmsuggest clear` also clears history and consent.

```sh
lmsuggest learn lora on    # prospective consent, independent of stats
# Optional: set LMSUGGEST_BASE to a licensed local Transformers directory; otherwise adapt native history logits.
lmsuggest eval --lora      # train and compare offline; never activates a version
lmsuggest eval --lora --unseen  # local Transformers base required; reports only, no version saved
lmsuggest adapter list     # base, compatibility, evaluation, active and previous version (0 = off)
lmsuggest adapter use 1    # explicit, passing compatible versions only
lmsuggest adapter disable  # adapter rollback restores the previous setting
lmsuggest learn lora off   # revoke and erase personal examples and versions
lmsuggest learn preferences on  # separate consent for explicit comparisons
lmsuggest eval --preferences    # compare lightweight ranking without enabling it
lmsuggest eval --dpo            # same pairs; only versions beating both baselines can be selected
lmsuggest learn preferences off # revoke and delete comparisons
lmsuggest eval ./history.zsh
lmsuggest eval --challenge dev   # fixed conditional-generation workflows, no model
lmsuggest eval --challenge test --llm  # held-out comparison with the running daemon
lmsuggest eval --corpus          # synthetic-copy-v1; add --llm for a running local model
lmsuggest eval --corpus --distill copy.json   # offline experiment; new file only
lmsuggest eval --corpus v2 --distill workflow.json  # learn actions and IDs, then reload int8
lmsuggest eval --corpus v2 --student workflow.json  # fixed unseen workflows; no activation
lmsuggest eval --combined 800 750 --next-ms 500    # running ChatML daemon; idle, selector lead and next edit (ms)
lmsuggest eval --lookahead-study 800 --next-ms 500 # local model; why idle generations miss the next edit
lmsuggest stats --lookahead                       # active shells with statistics and lookahead enabled, in memory only
lmsuggest eval --selection-study dev 750          # ChatML: fast vs current and evidence prompts; use test for final scoring
lmsuggest eval --corpus --student copy.json
lmsuggest eval --synthetic
lmsuggest eval --synthetic --llm
lmsuggest eval --synthetic --select
```

[challenge-v1 results and reproduction](docs/poc-evaluation.md#conditional-generation-challenge-v1): on 11 fixed probes with a simulated 500 ms deadline, terllm v5 saved three extra estimated keys. It did not correct any of the three wrong displays: generation runs only on misses.

[Independent challenge-v2](docs/poc-evaluation.md#independent-workflows-challenge-v2): `eval --challenge v2-dev` and `v2-test` replay separate synthetic workflows without executing them. Without a model the first final run got 1/8 targets right and stayed silent on both ambiguous inputs.

Explicit requests and recent typing take priority on the shared model. They can interrupt rule discovery or an ongoing evaluation. Rerun interrupted evaluations when the shells are idle.

`--select --lookahead-ms 500` simulates a 500 ms head start assuming the predicted word boundary matches. With a validated ChatML model, opt in using `export LMSUGGEST_SELECT=1`. The selector sees the order after any active personal ranking. Its decision takes precedence only if the input, context and ordered candidates still match at first display; stats attribute promoted suggestions to `selected`.

Opt in per shell with `export LMSUGGEST_LOOKAHEAD=1`. Idle inference after a command can supply a matching continuation on a fast miss without expanding blank-line display. This may increase power use. Opt-in stats attribute reused suggestions to `lookahead`. Compare with normal conditional inference using `lmsuggest eval --synthetic --llm --lookahead-ms 800`: assume 800 ms before typing, count unfinished predictions (`not_ready`) and additional top-one hits before the next edit (`timely_gained`).

`--llm` only connects to a compatible running daemon. If stopped, run `lmsuggest start` separately. Replay never starts or upgrades the daemon.

`--select` evaluates ChatML candidate selection without generation. Only a safe candidate number or `ABSTAIN` (hide automatic display, keep manual choices) is valid. Generation-only terllm, unavailable models, invalid and late replies retain the original ranking. Add `--llm` to generate on safe misses. `eval --synthetic --work structure --select --llm` compares the combined policy on the same events, using work suggestions before selection. Replay never changes live suggestions.

Improved adapters must also pass a local Zsh check using the saved weights and an eligible held-out ranking. `adapter list` includes hardware, cold/warm display times and paired key-echo measurements. Missing evidence blocks activation. Older versions without this check are incompatible.

Compare `personal+llm` with `personal` using `gained` and `lost` for event-level top-one changes. For history, `--holdout N` scores the last N eligible events. `--edit-ms-file FILE` supplies one next-edit interval in milliseconds per eligible event in chronological order instead of simulating 500 ms. `NA` means unavailable; `pending` is not rollout approval.

Replay scores each command before learning it. It never executes commands or updates your prediction history or statistics. Use a sanitized Zsh history file: shell-specific exclusions cannot be reconstructed. Use `--synthetic` for examples with output and failures, and add `--llm` to either input to compare the local model. [Replay metrics](docs/poc-evaluation.md#chronological-replay) measure matches, not actual acceptance.

## Usage statistics (opt-in)

`lmsuggest stats --coverage` counts each eligible prediction request, including the initial blank line, as one opportunity. Edits can start new requests. Cancellation before display counts as a miss. Redraws, late results and cycling do not start requests; one or more visible suggestions count as one displayed opportunity. `coverage` is the displayed percentage. `net_per_opportunity` divides net saved keys across all views by all opportunities, including misses.

Add `--periods` for UTC days or `--config` for model family, active adapter version (0 means off), work mode and policy at line start. Combine both for daily comparisons. These are settings, not attribution to the displayed candidate. Counts are committed only on eligible execution or abandonment; private, paused and pre-upgrade activity is unmeasured.

A work mode ending in `:structure` identifies structural fallback instead of embedding matches.

`lmsuggest stats --config` groups displays by contributing model, applied adapter version, shell work mode and policy. Model IDs use the model family and a local file metadata fingerprint, not paths or contents. Replacing or copying a file can change its ID. `disabled` means off, `unused` means enabled but not involved in that display, and `unknown` means missing attribution. Legacy displays are counted separately. Compare acceptance, correction cost, net keys and p95; groups below 20 displays are flagged. Different workloads can skew comparisons.

Combine `lmsuggest stats --periods --config` to compare the same groups by UTC day. Undated configurations count only in all-time totals. In vector modes the suffix identifies the displayed candidate: `:structure` (exact structure), `:embedding`, `:both`, `:fallback` (structure without usable vectors), or `:unused` (no retrieval contribution). Legacy vector modes use `:unknown` because the match method cannot be recovered.

Set `export LMSUGGEST_STATS=1` before `lmsuggest init zsh` in `.zshrc`, open a new shell, then run `lmsuggest stats`. Each source has its own row. Acceptance is full plus partial accepts divided by actual displays. Redraws and revisiting the same choice don't count again. Only Esc counts as rejection.

Use `lmsuggest stats --periods` for local UTC-day totals by configured options, not attribution. Start with `unset LMSUGGEST_LOOKAHEAD LMSUGGEST_SELECT` (control), then open a shell with either or both set to `1` before initialization. Keep model, adapter, work mode and workload comparable. Include fallback displays. Compare net keys per display and correction counts, not raw totals alone. Below 20 displays the p95 sample is flagged as insufficient; larger samples still have workload bias. Missing days, pre-upgrade data and periods without consent are unmeasured. These are not synthetic `eval` scores.

`saved` estimates inserted characters minus one key per acceptance or dismissal and two per cycle, before subsequent edits. Median and p95 measure milliseconds from requesting a prediction (or manually cycling) to setting ghost text in Zsh. `edited` counts corrections after acceptance, not typing after an accepted word.

`measured` counts displays since correction tracking began. `net_saved` subtracts `correction` and accepted characters discarded without execution from that subset's `saved`. Both cost fields are `NA` for legacy-only rows. Estimate one contiguous edit between acceptance and the next acceptance or execution: strip common ends and count deleted plus inserted characters, including pasted text (Unicode characters in a UTF-8 locale). Appending after word acceptance is free. This ignores cursor travel and undone edits; no keystroke log or intermediate buffer is stored.

Remove the setting to stop collecting display counts and latency in new shells. Even with statistics off, prediction history distinguishes typed and assisted commands. Accepted suggestions do not train history frequency or transitions; corrections have reduced frequency weight and do not teach transitions. Imported and older unmarked commands have unknown origin. `lmsuggest clear` deletes both history and statistics.

## Privacy and history

Recent execution context, including output sent to the local model, stays within the current Git worktree or, outside Git, the current directory. Other shells in that scope can contribute suggestions. General command history remains available across projects.
lmsuggest skips suggestions with missing inputs, such as files read by `cat`, `head`, `tail`, `less` or `wc`, paths for `ls` and `cd`, search paths for `grep` and `rg`, and sources for `cp` and `mv`. Relative paths are checked in the shell’s working directory. Search patterns and new output names need not exist. Unrecognized commands and shell expressions such as wildcards are left unchecked.
This also covers common wrappers such as `env -u LANG` and `sudo -u user`. Wrapper options that change directories or aren't recognized skip the check. For `cp` and `mv`, a new destination is allowed unless the command requires an existing directory (multiple sources, `-t`, or `cp --parents`).
Changing directory in a Zsh editing widget discards pending suggestions and predicts again for the same input in the new directory.

Each Zsh applies its own `HISTORY_IGNORE` and `LMSUGGEST_PRIVATE_COMMANDS` to complete suggestions. The next eligible suggestions fill up to three slots in rank order. Tied leaders still require manual selection. This does not erase existing history.
`LMSUGGEST_PRIVATE_COMMANDS='cat myprivate'` excludes command names, including ordinary aliases, `command`, `env`, `sudo`, `time` and pipeline stages, not matching arguments. This is a lexical check, not an interpreter: pause before using dynamic commands.

Predictions run locally. By default, lmsuggest imports your Zsh history on the first connection. It saves command history and prediction statistics in `${XDG_STATE_HOME:-$HOME/.local/state}/lmsuggest`. It doesn't persist raw terminal output or input you haven't executed.

Import skips undecodable commands including their continuation lines. `lmsuggest doctor` distinguishes skipped lines from a read error that stopped the import, without showing history text. `clear` removes these warnings without retrying the import.

**Run `lmsuggest-pause` before working with sensitive information.** Automatic filters can't catch every secret. Pausing lmsuggest doesn't stop Zsh from saving its own history.

| Command | Action |
|---|---|
| `lmsuggest-pause` / `lmsuggest-resume` | Pause or resume collection and suggestions in the current shell |
| `lmsuggest clear` | Delete prediction history and statistics without changing Zsh history. Commands whose start the daemon received before `clear` stay excluded even if they finish later. |
| `lmsuggest stop` | Stop the background service shared by your shells |

Native capture reads a snapshot of the pane locally before and after eligible commands. These snapshots can include earlier text. Only a fingerprint of the command boundary is kept between reads. Only new rows after a unique matching boundary are sent to the predictor. Cleared, scrolled or repeated commands may yield no output.

To disable all output capture, add `export LMSUGGEST_NO_PTY=1` before initialization in `~/.zshrc`. Set it to `0` to force the PTY wrapper instead, which can hide the foreground command and working directory from automatic titles. Leave it unset for automatic selection.

## Performance and testing

On a Ryzen 7 PRO 8840U running WSL2 (CPU only), median model inference time across 13 examples fell from 5,048 ms with a generic build to 674 ms with a CPU-optimized build and 544 ms after application optimizations. These figures measure model inference, not the time from a keystroke to the first history or rule-based suggestion.

### Core i5-12600H (NixOS, Zsh 5.9, release build)

**LLM inference:** With `llama-server` b12977 (CPU only) and `lxask-round4-Q4_K_M.gguf`, the first request took 2,090 ms including model startup. The median across the same 13 examples was 455 ms, with 8 finishing within 500 ms. The Ryzen measurements used different inference engine builds.

History search alone ranked the correct answer first in 1 of 10 examples. Context and history got all 10 right, so adding the LLM did not improve that score. The combined method also correctly showed no suggestion in the 3 remaining cases.

**Fast suggestions:** With the LLM disabled, we measured the time from sending `inventory show ` in one go to seeing `worker-8fb9` as ghost text, 20 times per configuration.

| Zsh configuration | Median | p95 |
|---|---:|---:|
| No syntax highlighting | 1.24 ms | 1.42 ms |
| `fast-syntax-highlighting` | 2.82 ms | 3.00 ms |
| `zsh-syntax-highlighting` 0.8.0 | 6.50 ms | 6.96 ms |

All three met the 30 ms p95 target.

Further reading:

- [Evaluation results and how to reproduce the tests](docs/poc-evaluation.md)
- [Configuration, data collection, and prediction rules](docs/poc-spec.md)
- [Glossary](GLOSSARY.md)

## Inspired by

- [zsh-autosuggestions](https://github.com/zsh-users/zsh-autosuggestions) — showing a suggestion inline as you type and letting you accept it with `→`.
- [terllm](https://github.com/partum55/terllm) — the default shell completion model and confidence policy.
- [lxask](https://github.com/arxhr007/lxask) — the original local command generation model.

See [Related work](docs/related-work.md) for a comparison with other shell prediction tools.
