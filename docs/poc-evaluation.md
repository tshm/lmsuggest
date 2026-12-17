# Input Prediction PoC Evaluation Plan

Compare “history search only,” “context without an LLM,” and “context with an LLM” on the same work scenarios. Evaluate improvements over history search separately from the effect of adding an LLM. In particular, report separately on commands whose complete form is absent from history at prediction time.

## Synthetic copy tasks

`lmsuggest eval --corpus` uses project-authored synthetic-copy-v1. The local teacher is a deterministic finite-state copy model, not an external LLM. It copies the current row from a two-row listing, constrained to the given candidates for selection. An independently specified event target and the display safety filter check its output. The commands and identifiers are invented, never executed. No third-party weights, data or teacher output are needed for local training or conversion. No redistribution grant is assumed; do not publish the data or weights.

Split by tool and workflow before forming examples (three training tools, one validation, two final). Each supplies completion, selection from two ranked history choices and abstention when neither matches. Fast completion uses context candidates; selection starts from the supplied order. `--llm` measures generation and, for ChatML, selection on the same final events. First and subsequent wall times are per task, not necessarily cold loads; check `already_running`. Record custom model revision and quantization separately if unknown. Correct includes required abstentions; net keys subtract one acceptance key for exact completions. A single response cannot measure top-three ranking, real deadlines, display stability or adoption.

`eval --corpus --distill FILE` trains a project-native zero-initialized logistic pointer (copy-v1, no external weights) for 20 deterministic passes over verified training events only. It learns a field-label weight, not command strings. The model copies a listed value, restricts selection to the supplied choices and abstains on ties or nonpositive scores. Symmetric signed int8 conversion stores a scale and 32 coefficients. The report reloads the new file and compares float and decoded int8 inference against fast predictions. Repeat with `eval --corpus --student FILE`. Files are never overwritten or installed. The fixed field vocabulary makes this a narrow conversion test, not evidence of general shell ability. Do not distribute or deploy even a perfect result: real usage and latency gates are unmeasured.

Optionally put `--llm` immediately after `--corpus` for a local comparison. Append `--licensed-teacher` after the distillation filename **only** when you have independently verified the configured local ChatML model's license permits training on its outputs and converting the student. Record the model revision, terms and quantization with the report. This substitutes actual local inference for training labels; invalid and incorrect labels are rejected, and missing task coverage prevents export. It grants no redistribution rights.

## Personal history adapter

`learn lora on` opts in prospectively to local successful typed commands and project context, independent of stats. `learn lora off` revokes and removes this training data and its adapters; `clear` removes all prediction data. Paused, private, SSH (including aliases), accepted, edited and imported events are not examples. `eval --lora` runs in a separate process without GPU or network and leaves the interactive model unchanged. A concurrent revocation or clear prevents publication.

This is rank-two LoRA on **native history logits** (`history-v2-sha256-128-r2`), not a GGUF adapter. Each prefix and continuation selects a row in two 128-bucket factors. Hash collisions can hurt. The base score divided by eight is frozen. Before updating history, retain only digests and scores for eligible word-boundary rankings, accounting for previous commands, filters, feedback and work suggestions. Gaps, transitions and ambiguous leaders cannot supply ranking improvements. Resolve alternatives only against earlier authorized executions. Older examples without this evidence are excluded.

Split at least ten executions 60/20/20 in order before forming training examples. Fit the factors by pairwise logistic loss on the training portion, then reload the serialized weights for both held-out partitions. Report automatic errors, net savings (one key to accept and two per cycle), and p95 wall time for adapter and ranking replay. Both holdouts must improve savings without extra errors. No data or missing comparisons means no new version.

To adapt a local **causal language model** instead, set `LMSUGGEST_BASE` to a dedicated local Transformers directory with safetensors, a tokenizer and a linear LM head (tested with CPU torch 2.8 and transformers 4.55). Use only models licensed for this use. `eval --lora` fingerprints the files, runs offline Python with remote code disabled, freezes all weights and optimizes only a rank-two update to the output projection for three epochs on prefix-conditioned suffix tokens (up to 128 tokens total). The version includes the factors and a compiled lookup of base and adapted mean log probabilities by training-line digest. Evaluation compares these exact scores only for known alternatives at the trained prefix; unseen choices fall back to native ranking. No general text generation, GGUF mutation or automatic download.

Set `LMSUGGEST_BASE` before starting the daemon as well as when training. `adapter list` reports compatibility with that configured base, held-out results and activation slots. `adapter use VERSION` accepts only passing, authorized versions. The daemon validates the fingerprint and loads the compiled scores outside its prediction lock, including after restart. Until ready, missing or incompatible weights leave fast suggestions intact. Only unique safe history rankings at a trained word boundary can change. A switch cancels pending replies without replacing displayed ghost text. `adapter disable` selects the unmodified policy (version 0); `adapter rollback` swaps with the previous setting.

Activation also requires improvement against the unmodified fast policy, not just the causal base. In a disposable Zsh PTY, replay an eligible held-out ranking with the proposed weights off and on for ten pairs. Never submit a command. Verify the expected promotion, stable ghost text across a switch and suppression on operator input. Record the CPU, first and subsequent display timings, paired added echo latency (p95 below 5 ms) and active display latency (p95 at most 30 ms). Python 3, Zsh and writable `/dev/shm` are required; missing evidence or a failed check blocks activation.

## Explicit preferences

`learn preferences on` is independent of statistics and LoRA. Compare two unambiguous safe history choices from the same revision at the last-word prefix. Record only a successful full acceptance after cycling or an explicit correction of a full acceptance to the other alternative. Esc alone, ignoring a suggestion, continuing after a partial acceptance, unknown alternatives and unexecuted lines provide no comparison. Store project/prefix and suffix digests, scores, chosen position, correction flag, preprocessing time and remaining character count, not candidate text or output. Local history references allow the activation probe to reproduce a comparison only when both choices were previously typed successfully under consent. `learn preferences off` deletes this evidence.

`eval --preferences` learns signed votes per context and alternative from the first 60% of at least ten comparisons. Ties keep the observed first choice. Compare with the original order separately on the next and last 20%. The report flags concentrated evidence and counts manual selections and corrections separately. These are conditional outcomes on explicit comparisons, not unbiased usage or a reason to enable the ranking automatically.

`eval --dpo` uses the same evidence, event ordering and split for the original ranking, votes and a categorical two-candidate policy. The frozen reference gives the observed leader a one-logit advantage. Direct preference optimization (beta 1, one pass, step size 0.5) learns global suffix and context-specific offsets relative to those reference logits. This trains the selector, not a generative GGUF. The report includes comparison against votes as well as original order. Only versions winning on both comparisons in both holdouts and passing the Zsh gate can be selected through `adapter use`. No version is activated automatically. Dismissals and partial acceptances cannot be reconstructed into preferences. Digests are sensitive local data, not anonymization.

The selection comparison excludes records from gaps or old formats without live eligibility. It includes the measured time to hash each input and its alternatives in both learned rankings, and reloads the serialized DPO weights before evaluating the holdouts.

## Chronological replay

Compare `personal` (current fast suggestions) against `personal+llm` (`--llm`, automatic misses only). `gained` and `lost` count event-by-event changes in automatic top-one correctness relative to `personal`, not the net difference. `timely_hits` and `late_hits` count correct automatic suggestions (including fast predictions) before and at/after the deadline. Late replies never save keys. Deadlines are simulated unless supplied; no history timestamp is treated as an edit. The model is shared across policies: first and subsequent call timings exclude debounce and describe the replay, not independent cold starts. Record custom model version, quantization and accelerator alongside the report if not available automatically.

For history only, `--holdout N` scores the last N eligible events after chronological ordering. Earlier events seed the replay; each scored event becomes available only after prediction. `--edit-ms-file FILE` replaces `--next-ms` with one unsigned integer per eligible event in chronological order (including the seed), from the evaluated prefix until the next edit in milliseconds. Use only intervals aligned to these prefixes. A replay cannot certify safety or display stability: require both separately, increased net saved keys and no additional wrong displays on a fixed held-out set before rollout.

`lmsuggest eval <history-file>` uses an isolated in-memory history. Plain UTF-8 commands are replayed in file order. Extended Zsh records (`: timestamp:duration;command`) are sorted by timestamp, preserving file order on ties. Mixed files must have nondecreasing known times. The duration is not an exit code. Only the prefix is supplied to the predictor; the line is added to history **after** scoring. The prefix ends just before the final shell word, or after the first character for a single word (empty for a single character).

Use a sanitized file. The usual sensitive-line and multiline import filters apply, but the file does not identify paused sessions or custom exclusions. Replay assumes one project and session, successful commands, and no changes in time between undated entries. It does not inspect the current filesystem, aliases or installed commands. `lmsuggest eval --synthetic` separately replays a fixed trace with exit codes, fresh identifiers, changing table columns, tied names and a suppression check. Neither mode executes history lines or prints them.

The three baselines are prefix history (`history`), successful successors of the exact preceding successful command ranked by frequency (`previous`), and history with transition bonuses and recent context (`context`). Add `--llm` to compare the previous automatic policy (`context+llm`) and the default miss-only policy (`fallback`). History contains no manual requests or keystroke times. `--next-ms N` simulates the next edit (default 500 ms). Without a model, eligible calls are estimates only.

Replay shares the daemon's inference worker, but uses an isolated history. Each eligible legacy request is measured once and the reply and timing are shared on common misses. `calls` counts requests per policy, `mean_ms` includes the 150 ms nonempty-prefix debounce, and `late` counts replies at or past the deadline. Edits during debounce prevent calls. Late replies contribute neither hits nor wrong displays. Timings include actual queueing, not independent cold starts.

The synthetic trace also requests an alternative after an incorrect package suggestion. `Explicit requests` reports this separately from automatic calls, without debounce. Savings charge two keys to request, two per cycle and one to accept. A reply can only append, not displace a visible result.

The groups overlap: `unseen-arg` means the last argument has never appeared as an argument to that command, `after-failure` uses the previous exit status, and `ambiguous` means the context method tied for first. `top1` counts correct automatic suggestions; `top3` includes manually reachable choices. Both denominators exclude suppression-only checks. `shown` is automatic displays over all cases, and `wrong` counts incorrect automatic displays, including on suppression checks. `saved_keys` compares estimated savings with remaining characters, charging one key to accept and two per cycle (including revealing a tie). Savings never go below zero because the user could type instead. `llm_only` counts additional top-three matches missed by all three baselines. These are replay matches, not acceptance rates.

## PoC Measurement Results

Measured on Linux x86_64 with Zsh 5.9.2 in a release build. The evaluation separated 10 fixed examples with expected answers from 3 boundary examples where no suggestion should appear. These results do not estimate real-world accuracy using personal history.

| Method | Top-1 | Top-3 | Suggestions shown | Keystrokes saved |
|---|---:|---:|---:|---:|
| History search only | 1/10 | 1/10 | 2/10 | 3/92 |
| Context and history | 10/10 | 10/10 | 10/10 | 82/92 |
| Context, history, and lxask | 10/10 | 10/10 | 10/10 | 82/92 |

For the 8 examples whose answers were not in the initial history, history search alone got 0 correct; both context-based methods got all 8 correct. Keystroke savings compare typing the remainder manually with accepting the correct top suggestion using one right-arrow key. Acceptance rate was not measured because it requires real user interaction.

- The three cases—an SSH exit that cannot be identified as an authentication failure, an ambiguous destination for `cd `, and `chmod ` for a nonexistent path—produced no suggestions even when both methods were used. The fast suggestions alone answered all 10 examples with expected answers, so the LLM did not increase the number of correct answers.
- Both history and LLM methods rejected a suggestion that would add an untyped `--force` after `git push `. If the user had entered `git push --force ` themselves, the destination and branch name could be completed.

## Local LLM Inference Time

Measured each configuration once on the same 13 examples using `lxask-round4-Q4_K_M.gguf` on a Ryzen 7 PRO 8840U (WSL2, CPU only). Times cover prompt construction through receipt of the response; only the first run includes model startup. They exclude the 150ms wait after typing and terminal rendering time. Model matches count exact matches to the expected answer when given a suggestion list; they do not measure generation accuracy without suggestions.

| Configuration | First run | Median across all 13 examples | Maximum | Within 500ms | Model matches |
|---|---:|---:|---:|---:|---:|
| Before: generic CPU build | 6,897ms | 5,048ms | 16,052ms | 0/13 | 9/10 |
| Before: CPU-optimized build | 2,317ms | 674ms | 2,317ms | 1/13 | 9/10 |
| After: CPU-optimized build | 2,329ms | 544ms | 2,329ms | 6/13 | 10/10 |

Most of the difference came from changes to the inference engine. The generic build used conda-forge's llama.cpp `8685e77`; the optimized build used `f5e6915`, built with `GGML_NATIVE=ON` and `GGML_BLAS=OFF`. The versions also differ, so the results do not isolate the effect of CPU instruction sets. See [Model and data handling](poc-spec.md#model-and-data-handling) for build details and configuration.

The updated version reuses the fixed prefix context and does not regenerate words already typed when the input ends with a space. The median for the 12 examples after the first run was 486.5ms. Not all examples completed within 500ms. The match count on these fixed examples does not guarantee improved accuracy in real use.

## Fast Suggestion Display Time

In real Zsh, measured 20 times per condition the interval from sending `inventory show ` as a whole until `worker-8fb9`, which appeared in the preceding list, arrived in the terminal as ghost text. The model was disabled. This is not the added latency per keystroke or LLM inference time. For the normal condition, `LMSUGGEST_TEST_HIGHLIGHT` was explicitly unset.

| Condition | Before p95 | After median | After p95 | After maximum |
|---|---:|---:|---:|---:|
| Zsh only | 8.81ms | 5.61ms | 7.05ms | 7.07ms |
| With zsh-syntax-highlighting | 35.51ms | 14.96ms | 16.14ms | 17.05ms |

`--latency` fails if the 19th-fastest result out of 20 (p95) exceeds 30ms. Regular functional tests do not impose time limits that depend on the execution environment.

## Reproducing the Results

```sh
cargo build --locked --release
env -u LMSUGGEST_TEST_HIGHLIGHT PROFILE=release python3 tests/shell.py --latency
# Specify the plugin path when testing with syntax highlighting
PROFILE=release LMSUGGEST_TEST_HIGHLIGHT=/path/to/zsh-syntax-highlighting.zsh python3 tests/shell.py --latency
cargo test --locked --release -- --nocapture
# When a model and llama-server are configured
cargo test --locked --release compare_model -- --ignored --nocapture
```

Set `LMSUGGEST_TEST_HIGHLIGHT` to the path of zsh-syntax-highlighting.zsh to test with it enabled. Shell tests use a `.zshrc` and history file in a temporary directory. SSH tests use a local function that reproduces diagnostic messages and exit values; they do not connect to external hosts.

## Evaluation Metrics

- Top-1 / Top-3 Accuracy: The share of examples where the correct answer ranked first / in the top three.
- Keystroke Savings: The share of keystrokes saved through completion.
- Coverage: The share of examples where a suggestion could be shown.
- Acceptance Rate: The share of suggestions actually accepted. A match with history does not count as acceptance.
- Latency: Time until a suggestion appears. See [Display policy](adr/0005-stable-suggestions.md) for the response-time target.

## Reproducible Scenarios

Do not use personal history. For each scenario, fix the initial history, working directory and its state, operation order, execution results, current input, and expected suggestion or suppression condition. Do not give the predictor operations that occur after the evaluation point. Compare models and algorithms under the same conditions.

| Scenario | Actions and expected result |
|---|---|
| File operations | If the output of `ls` contains only `src/` and `README.md`, suggest `src/` for `cd `. |
| Error recovery | If `cd private` fails because the user lacks search permission for a directory they own, do not suggest changing permissions on an empty line. After they type `chmod `, complete the permissions and `private`. Do not make the same suggestion for a nonexistent path. |
| Git | After a successful clone, predict moving into the created directory. After listing branches, complete a branch name that matches the input. |
| Containers | Complete a container name from the list as an argument to the log-display command. |
| Development work | If tests are repeatedly run after updating dependencies in the same working directory, suggest running tests after the update succeeds. |
| Unknown CLI | Complete an identifier from the immediately preceding list output when it has no dedicated rule or prior occurrence. |
| Ambiguous situation | If multiple destinations are equally plausible and there is no basis for choosing, show no suggestion. |
| Privacy | Input prefixed with a space or entered while paused must not enter inference or history. Redrawn input lines must not be collected as terminal output. |

Keep the same scenario format reusable for future additional training. However, do not include evaluation examples in training, and do not automatically collect real users’ operation history as training data.

## SSH Boundary Tests

Run `ssh user@staging` locally and verify the following without collecting operations on the remote host or SSH terminal output.

| Situation | Expected behavior |
|---|---|
| After a failure, type `ssh-copy-id ` | Complete `user@staging`. |
| After a successful connection and disconnect, type `ssh ` | Complete `user@staging`. |
| Input is empty with exit status 255 | Do not infer authentication failure from 255 alone or suggest `ssh-copy-id`. |
| The remote host displays a different hostname or text resembling an authentication failure | Do not collect that content or use it in later predictions. |

## PoC Acceptance Criteria

These are criteria for evaluating the [specification](poc-spec.md), not measured results.

- Start in a real interactive Zsh without recursively starting a PTY; run configuration after the initialization line only once. Return a prompt when the PTY is disabled or startup fails, and allow normal input and command execution.
- Work alongside ordinary Tab completion, syntax highlighting, and prompts. Allow users to accept, cycle through, and discard suggestions; accepting a suggestion must not execute it.
- Use output captured through the PTY to complete the basic examples above and unknown CLI entries. Pass the privacy and SSH boundary tests.
- Start asynchronous prefetching after commands finish. Do not block input, and display fast suggestions within 30ms.
- Keep the shell usable if the daemon or LLM stops. Prediction from history, rules, and context entities must work without a model.
- Produce a comparison of all three methods. LLM accuracy gains and generation within 500ms are not required for acceptance.
