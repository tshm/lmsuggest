# lmsuggest — Predictive suggestions for Zsh

lmsuggest predicts what you'll type next based on the task at hand. The main goal is to infer arguments such as hostnames and directory names from recent command results, even for commands that aren't in your history. See the [glossary](../GLOSSARY.md) for terminology and the [evaluation plan](poc-evaluation.md) for acceptance criteria.

## Installation and startup

Requirements: Linux, Zsh 5.9 or later, Rust 1.89 or later, and a C compiler. The build bundles SQLite. Run the following command from the repository root, then add the installation directory to `PATH`.

```sh
cargo install --path . --locked
```

Put this line at the top of your interactive `.zshrc`, before any other initialization:

```zsh
eval "$(lmsuggest init zsh)"
```

- Rust handles the per-user daemon, PTY relay, prediction, and SQLite access. Zsh handles startup, notifications before and after commands, input capture, display, and key bindings.
- The daemon starts automatically. In tmux, Herdr, Kitty and WezTerm, check for native pane access at startup. Do not wrap these shells by default: wrapping hides the foreground command and working directory from automatic titles. Only use output after a unique command boundary verified against the pre-execution snapshot. If access fails, keep predicting without terminal output.
- Other terminals use a PTY by default. Set `LMSUGGEST_NO_PTY=0` before initialization to force wrapping. The interactive Zsh running inside the PTY also [reads `.zshrc` at startup](https://zsh.sourceforge.io/Doc/Release/Files.html#Startup_002fShutdown-Files). Initialization must prevent recursive wrapping and run the user configuration after the initialization line exactly once. If startup fails, the user can continue in a normal Zsh session.
- lmsuggest replaces `zsh-autosuggestions`. Standard Tab completion, `zsh-syntax-highlighting`, and existing prompt themes should keep working.

Set `LMSUGGEST_NO_PTY=1` before initialization to disable all terminal output capture. Prediction data defaults to `${XDG_STATE_HOME:-$HOME/.local/state}/lmsuggest`. To change it, export `LMSUGGEST_HOME` with the absolute path to a directory private to your user account.

## Controls

| Action | Keys or command |
|---|---|
| Accept the entire suggestion / the next word | `→` / `Ctrl+→` |
| Cycle through suggestions / dismiss the suggestion | `Ctrl+X Ctrl+N` / `Esc` |
| Show the current suggestion's source and processing time | `Ctrl+X Ctrl+E` |
| Pause / resume collection and prediction in this shell | `lmsuggest-pause` / `lmsuggest-resume` |
| Delete prediction history and learning statistics | `lmsuggest clear` |
| Stop the daemon | `lmsuggest stop` |

lmsuggest imports existing commands from `$HISTFILE` only on the first connection. It skips the import if `HISTORY_IGNORE` or `LMSUGGEST_PRIVATE_COMMANDS` is set. It never rereads the file, even after a restart or after you clear prediction history. `lmsuggest-pause` doesn't stop Zsh from saving its own history.

Pause before working with sensitive information. To exclude specific commands, list their names in `LMSUGGEST_PRIVATE_COMMANDS='command1 command2'`. Filters for leading spaces and known sensitive patterns can't detect every secret in arbitrary output. With a single PTY, output from other jobs can mix with the output of a command allowed for capture.

## Input and prediction

Show one suggestion as ghost text: a full command on an empty line, or just the continuation of a partially typed command. Never correct text the user has already typed. Show nothing if the evidence is weak. Right Arrow accepts the full suggestion, Ctrl+Right Arrow accepts one word, and Esc dismisses it. Cycling through alternatives uses a separate key binding from Tab. Accepting a suggestion never executes it.

The [predictor](adr/0002-independent-predictor.md) uses history, rules for common patterns, context entities, and asynchronous local inference. [Current task context](adr/0003-context-and-learning.md) takes precedence over habitual behavior. Start predicting as soon as a command finishes. Never automatically replace a visible suggestion while the input stays the same. The [display and safety rules](adr/0005-stable-suggestions.md) apply to every suggestion source.

Hide explanations by default. On request, show the suggestion's source, how it relates to the current session, how many commands ago the relevant action occurred, and the processing time. Don't log raw input or output to generate explanations.

## Model and data handling

The LLM is optional. Put a build of llama.cpp's `llama-server` with Unix domain socket and token logprob support on `PATH`, or set `LMSUGGEST_LLAMA_SERVER` to the executable's absolute path. The following command downloads the [terllm v5 GGUF](https://huggingface.co/partum/terllm/tree/main/v5) (about 105 MB) and verifies its SHA-256 checksum:

```sh
lmsuggest download
```

To use an existing GGUF file, skip the download and export `LMSUGGEST_MODEL` with its absolute path before initialization. If the daemon is already running, run `lmsuggest stop` and open a new Zsh session. All sessions share the model. The daemon unloads it after 30 minutes of inactivity.

For CPU inference, choose a `llama-server` build that supports the target machine's instruction set. If a generic build is slow, run the following commands in the [llama.cpp](https://github.com/ggml-org/llama.cpp) source directory. Don't distribute binaries built with `GGML_NATIVE=ON` to machines with different CPUs.

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DGGML_NATIVE=ON -DLLAMA_BUILD_UI=OFF
cmake --build build --target llama-server -j 8
export LMSUGGEST_LLAMA_SERVER="$PWD/build/bin/llama-server"
```

By default, llama.cpp chooses the thread count and GPU allocation. To override these settings, run `export LLAMA_ARG_N_GPU_LAYERS=0` for CPU-only inference or `export LLAMA_ARG_THREADS=4` for four generation threads before starting the daemon.

- Distribute the application and model separately. Download a model only on explicit request and allow users to supply a local GGUF file. Evaluate the existing lxask model first. If the model is absent or inference fails, continue suggesting commands from history, rules, and context entities.
- Limit [terminal output capture](adr/0004-terminal-capture.md). Exclude input that starts with a space or was entered while paused before sending prediction requests. Never collect actions or output from remote SSH sessions.
- Keep [prediction history](adr/0006-user-daemon-and-history.md) separate from shell history and let users delete it. Never persist raw output or unexecuted input.
- [Run inference locally](adr/0001-local-inference-for-poc.md) for the PoC. Consider remote APIs with anonymized data and fine-tuning a dedicated model only after the PoC.
