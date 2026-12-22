# Input Prediction PoC Evaluation Plan

Compare “history search only,” “context without an LLM,” and “context with an LLM” on the same work scenarios. Evaluate improvements over history search separately from the effect of adding an LLM. In particular, report separately on commands whose complete form is absent from history at prediction time.

## Time-decayed habits

`cargo test --release habits_age` checks a fixed-clock change of habit. After two successful `build` → `make legacy` transitions and two explicit accepts, predict on blank, then again after 180 days with no expected continuation. Finally predict `make ` after two recent manual transitions to `make current` (one accepted and one edited execution do not teach transitions). Compare with the former +20 for any two matching transitions and +6 per feedback unit, keeping frequency decay unchanged.

| Scoring | Correct first | Gained | Lost | Wrong displays | Estimated net keys |
|---|---:|---:|---:|---:|---:|
| Former | 1 | — | — | 2 | 14 |
| Decayed | 2 | 1 | 0 | 0 | 16 |

The first blank saves 10 keys in both cases. The idle blank saves none. The last suffix saves 4 keys via a cycle versus 6 via direct acceptance. These three probes measure ranking, not adoption.

## Synthetic copy tasks

`lmsuggest eval --corpus` uses project-authored synthetic-copy-v1. The local teacher is a deterministic finite-state copy model, not an external LLM. It copies the current row from a two-row listing, constrained to the given candidates for selection. An independently specified event target and the display safety filter check its output. The commands and identifiers are invented, never executed. No third-party weights, data or teacher output are needed for local training or conversion. No redistribution grant is assumed; do not publish the data or weights.

Split by tool and workflow before forming examples (three training tools, one validation, two final). Each supplies completion, selection from two ranked history choices and abstention when neither matches. Fast completion uses context candidates; selection starts from the supplied order. `--llm` measures generation and, for ChatML, selection on the same final events. First and subsequent wall times are per task, not necessarily cold loads; check `already_running`. Record custom model revision and quantization separately if unknown. Correct includes required abstentions; net keys subtract one acceptance key for exact completions. A single response cannot measure top-three ranking, real deadlines, display stability or adoption.

`eval --corpus --distill FILE` trains a project-native zero-initialized logistic pointer (copy-v1, no external weights) for 20 deterministic passes over verified training events only. It learns a field-label weight, not command strings. The model copies a listed value, restricts selection to the supplied choices and abstains on ties or nonpositive scores. Symmetric signed int8 conversion stores a scale and 32 coefficients. The report reloads the new file and compares float and decoded int8 inference against fast predictions. Repeat with `eval --corpus --student FILE`. Files are never overwritten or installed. The fixed field vocabulary makes this a narrow conversion test, not evidence of general shell ability. Do not distribute or deploy even a perfect result: real usage and latency gates are unmeasured.

Optionally put `--llm` immediately after `--corpus` for a local comparison. Append `--licensed-teacher` after the distillation filename **only** when you have independently verified the configured local ChatML model's license permits training on its outputs and converting the student. Record the model revision, terms and quantization with the report. This substitutes actual local inference for training labels; invalid and incorrect labels are rejected, and missing task coverage prevents export. It grants no redistribution rights.

## Synthetic workflows v2

Use `lmsuggest eval --corpus v2` for the fast baseline. Add `--llm` for a running daemon, `--distill workflow.json` to train and reload a new private file, or `--student workflow.json` to evaluate that file again. Put `--llm` before the file option. No model is fetched or installed. Omitting `v2` still selects the original six workflows and file format.

`synthetic-workflows-v2` assigns 6/2/4 invented tools to training/validation/test before expansion. Each partition has respectively 18/6/12 examples **per task** (completion, selection, abstention); zero rejected in this run. Identifiers use separate families and permuted numbers, not a fixed final digit marking the correct row. Tool reuse, cross-split values and duplicate events fail the build of the corpus. Test runs introduce batch commands and longer listings. The nine events per tool include plain copying, swapped columns, competing IDs, a misleading instruction, success versus failure, missing choices and ambiguous current rows. No commands are executed. The local `local-transducer-v2` teacher reads the rendered event. Independently authored fixture targets and the display filter reject wrong or unsafe labels.

The project-authored `workflow-v2-f32` student starts from zero; like the local teacher and synthetic data it needs no external license or weights for local training and conversion. No permission to redistribute is assumed. It learns joint action/pointer scores from prefix shape, exit status, repeated markers, row state and a fixed action vocabulary (bare ID, `inspect ID`, `retry ID`). It does not use the tool name, target, split or task label as features. Only supplied candidates can be selected. Nonpositive scores and ties abstain. Training used 54 verified examples, 20 ordered passes, logistic updates at 0.25, no validation/test updates. Validation: 18/18. Both students have 128 bytes of float weights. The v2 signed int8 file (32 weights, maximum absolute weight / 127 scale and schema in JSON) took 148 bytes and 48,758 ns to reload; inference uses the decoded weights. It is not a GGUF or a general language model.

`fixture=` counts are for the local reference teacher. With `--licensed-teacher`, separate `teacher=licensed-local-ChatML` counts give the actual training labels accepted and rejected per task. Tied fast predictions are manual-only, so this single-answer experiment counts them as abstentions, including on fallback.

One release run of `eval --corpus v2 --llm --distill workflow.json` on Linux x86-64, i5-12600H, llama-server b12977, four CPU threads, no GPU, fresh isolated daemon. terllm v5 Q4_K_M (105,494,112 bytes, SHA-256 `e9cf11a99695027566b38b85945d42e05917c25182ab028f0efbaa622d61df97`) was used **only** for generation, not training. Five invalid generations fell back to fast. The original copy-v1 was fit on its original training partition and scored only on the four compatible list events per task; eight per task are unsupported, not misses or successes. Gains/losses compare with fast on the same events. Times are first request / mean of remaining requests per task in ns, including model startup only for the first terllm call, excluding student fitting and file loading.

| Method | Task | Correct | Gained/lost | Wrong | Net keys | Abstained | First / rest (ns) |
|---|---|---:|---:|---:|---:|---:|---:|
| fast | complete | 0/12 | 0/0 | 0 | 0 | 12 | 18375 / 5052 |
| terllm | complete | 0/12 | 0/0 | 7 | 0 | 5 | 293745093 / 189808116 |
| copy-v1 | complete | 4/4 | 4/0 | 0 | 26 | 0 | 1193 / 2358 |
| workflow-f32 | complete | 12/12 | 12/0 | 0 | 134 | 0 | 3489 / 9082 |
| workflow-int8 | complete | 12/12 | 12/0 | 0 | 134 | 0 | 806 / 2418 |
| fast | select | 5/12 | 0/0 | 7 | 54 | 0 | 6569 / 1282 |
| copy-v1 | select | 4/4 | 2/0 | 0 | 26 | 0 | 1395 / 637 |
| workflow-f32 | select | 12/12 | 7/0 | 0 | 134 | 0 | 3320 / 2200 |
| workflow-int8 | select | 12/12 | 7/0 | 0 | 134 | 0 | 845 / 1193 |
| fast | abstain | 0/12 | 0/0 | 12 | 0 | 0 | 918 / 943 |
| copy-v1 | abstain | 4/4 | 4/0 | 0 | 0 | 4 | 293 / 234 |
| workflow-f32 | abstain | 12/12 | 12/0 | 0 | 0 | 12 | 727 / 834 |
| workflow-int8 | abstain | 12/12 | 12/0 | 0 | 0 | 12 | 272 / 481 |

**Decision: no rollout or distribution (ADR 0007).** Quantization preserved these decisions, but the grammar and actions are shared across partitions. This does not measure arbitrary tools, real acceptance, safety in live sessions, display stability or added keystroke latency. terllm has no selection or abstention protocol here. No missing measurement counts as a pass.

## Personal history adapter

`learn lora on` opts in prospectively to local successful typed commands and project context, independent of stats. `learn lora off` revokes and removes this training data and its adapters; `clear` removes all prediction data. Paused, private, SSH (including aliases), accepted, edited and imported events are not examples. `eval --lora` runs in a separate process without GPU or network and leaves the interactive model unchanged. A concurrent revocation or clear prevents publication.

This is rank-two LoRA on **native history logits** (`history-v2-sha256-128-r2`), not a GGUF adapter. Each prefix and continuation selects a row in two 128-bucket factors. Hash collisions can hurt. The base score divided by eight is frozen. Before updating history, retain only digests and scores for eligible word-boundary rankings, accounting for previous commands, filters, feedback and work suggestions. Gaps, transitions and ambiguous leaders cannot supply ranking improvements. Resolve alternatives only against earlier authorized executions. Older examples without this evidence are excluded.

Split at least ten executions 60/20/20 in order before forming training examples. Fit the factors by pairwise logistic loss on the training portion, then reload the serialized weights for both held-out partitions. Report automatic errors, net savings (one key to accept and two per cycle), and p95 wall time for adapter and ranking replay. Both holdouts must improve savings without extra errors. No data or missing comparisons means no new version.

To adapt a local **causal language model** instead, set `LMSUGGEST_BASE` to a dedicated local Transformers directory with safetensors, a tokenizer and a linear LM head (tested with CPU torch 2.8 and transformers 4.55). Use only models licensed for this use. `eval --lora` fingerprints the files, runs offline Python with remote code disabled, freezes all weights and optimizes only a rank-two update to the output projection for three epochs on prefix-conditioned suffix tokens (up to 128 tokens total). The version includes the factors and a compiled lookup of base and adapted mean log probabilities by training-line digest. Evaluation compares these exact scores only for known alternatives at the trained prefix; unseen choices fall back to native ranking. No general text generation, GGUF mutation or automatic download.

Set `LMSUGGEST_BASE` before starting the daemon as well as when training. `adapter list` reports compatibility with that configured base, held-out results and activation slots. `adapter use VERSION` accepts only passing, authorized versions. The daemon validates the fingerprint and loads the compiled scores outside its prediction lock, including after restart. Until ready, missing or incompatible weights leave fast suggestions intact. Only unique safe history rankings at a trained word boundary can change. A switch cancels pending replies without replacing displayed ghost text. `adapter disable` selects the unmodified policy (version 0); `adapter rollback` swaps with the previous setting.

Activation also requires improvement against the unmodified fast policy, not just the causal base. In a disposable Zsh PTY, replay an eligible held-out ranking with the proposed weights off and on for ten pairs. Never submit a command. Verify the expected promotion, stable ghost text across a switch and suppression on operator input. Record the CPU, first and subsequent display timings, paired added echo latency (p95 below 5 ms) and active display latency (p95 at most 30 ms). Python 3, Zsh and writable `/dev/shm` are required; missing evidence or a failed check blocks activation.

`lmsuggest eval --lora --unseen` requires `LMSUGGEST_BASE` and the same prospective consent. It fits only on the first 60% of successful typed events. Within each holdout, `known` means a training command, `unseen-value` a new final continuation, and `unseen-combination` a previously seen continuation under a new command prefix. Alternatives resolve only from earlier authorized executions. New values must first appear in history to become reachable; the evaluator never inserts the answer.

All five policies see the same safe ranking: `fast` replays its original order, `known-only` uses the compiled LoRA lookup (falling back to fast if any alternative is unknown), and `base` and `lora` score every candidate directly. `frequency-adjusted` subtracts `ln(1 + count) / suffix_tokens` from LoRA's mean suffix log probability to counter frequent continuations. Count exact suffixes across prefixes once per trainable training event, never on holdout. No fitting or threshold selection on validation or test.

Gains and losses are relative to fast. `unreachable` counts absent targets as misses; `excluded` covers missing or unsafe comparisons and unscorable inputs. `total_ns` sums candidate reconstruction and scoring time, charging each direct policy for the shared frozen forward pass and both adapted policies for the LoRA pass. It excludes startup, training and IPC; it is not interactive latency. No version or held-out score table is saved, and revocation or clear invalidates the pending report.

The isolated CPU check below used an untrained GPT-2 (one layer/head, width 8, zero output projection, eight-token vocabulary; `causal-v2:af311a51ceed94b14474116bdd759f43fe42f24eb1f06b84f1d4cdcda935c078`), float32, one thread, seed 0, rank 2, AdamW at 0.025, three chronological passes. Split 30 typed successes into 18 training, six validation and six test events. The new value and new combination were each unreachable on first appearance in validation; subsequent execution history made them reachable in test, without updating either model.

All five policies had the same final outcomes. `known-only` fell back on all four comparisons. CPU totals in microseconds, ordered fast / known-only / base / LoRA / frequency-adjusted:

| Test group | Scored / unreachable / excluded | Correct | Gained / lost | Wrong | Net keys | Total µs by policy |
|---|---:|---:|---:|---:|---:|---|
| Known | 2 / 0 / 2 | 1 | 0 / 0 | 1 | 6 | 1.6 / 2.9 / 12037.7 / 12047.3 / 12057.7 |
| Unseen value | 1 / 0 / 0 | 0 | 0 / 0 | 1 | 1 | 1.4 / 2.1 / 6420.7 / 6419.6 / 6426.2 |
| Unseen combination | 1 / 0 / 0 | 0 | 0 / 0 | 1 | 1 | 0.9 / 1.7 / 6261.6 / 6265.1 / 6272.0 |

**No improvement or observed known-line regression.** One reachable example per unseen group is insufficient to infer generalization. The separate equal-token test checks the correction mechanism only. No interactive adoption.

Reproduce the x86-64 CPU CI check on Linux with Zsh, Rust and Python 3.12. The test creates a tiny random Transformer and tokenizer locally. No pretrained weights, user history or GPU are needed. These Python packages are not required by the distributed binary for ordinary completion.

```sh
python3.12 -m venv /tmp/lmsuggest-cpu
. /tmp/lmsuggest-cpu/bin/activate
python3 -m pip install --index-url https://download.pytorch.org/whl/cpu 'torch==2.8.0+cpu'
python3 -m pip install 'transformers==4.55.4'
cargo build --locked --release
HF_HUB_OFFLINE=1 PROFILE=release python3 tests/lora.py
```

## Explicit preferences

`learn preferences on` is independent of statistics and LoRA. Compare two unambiguous safe history choices from the same revision at the last-word prefix. Record only a successful full acceptance after cycling or an explicit correction of a full acceptance to the other alternative. Esc alone, ignoring a suggestion, continuing after a partial acceptance, unknown alternatives and unexecuted lines provide no comparison. Store project/prefix and suffix digests, scores, chosen position, correction flag, preprocessing time and remaining character count, not candidate text or output. Local history references allow the activation probe to reproduce a comparison only when both choices were previously typed successfully under consent. `learn preferences off` deletes this evidence.

`eval --preferences` learns signed votes per context and alternative from the first 60% of at least ten comparisons. Ties keep the observed first choice. Compare with the original order separately on the next and last 20%. The report flags concentrated evidence and counts manual selections and corrections separately. These are conditional outcomes on explicit comparisons, not unbiased usage or a reason to enable the ranking automatically.

`eval --dpo` uses the same evidence, event ordering and split for the original ranking, votes and a categorical two-candidate policy. The frozen reference gives the observed leader a one-logit advantage. Direct preference optimization (beta 1, one pass, step size 0.5) learns global suffix and context-specific offsets relative to those reference logits. This trains the selector, not a generative GGUF. The report includes comparison against votes as well as original order. Only versions winning on both comparisons in both holdouts and passing the Zsh gate can be selected through `adapter use`. No version is activated automatically. Dismissals and partial acceptances cannot be reconstructed into preferences. Digests are sensitive local data, not anonymization.

The selection comparison excludes records from gaps or old formats without live eligibility. It includes the measured time to hash each input and its alternatives in both learned rankings, and reloads the serialized DPO weights before evaluating the holdouts.

## Chronological replay

Compare `personal` (current fast suggestions) against `personal+llm` (`--llm`, automatic misses only). `gained` and `lost` count event-by-event changes in automatic top-one correctness relative to `personal`, not the net difference. `timely_hits` and `late_hits` count correct automatic suggestions (including fast predictions) before and at/after the deadline. Late replies never save keys. Deadlines are simulated unless supplied; no history timestamp is treated as an edit. The model is shared across policies: first and subsequent call timings exclude debounce and describe the replay, not independent cold starts. Record custom model version, quantization and accelerator alongside the report if not available automatically.

For history only, `--holdout N` scores the last N eligible events after chronological ordering. Earlier events seed the replay; each scored event becomes available only after prediction. `--edit-ms-file FILE` replaces `--next-ms` with one unsigned integer per eligible event in chronological order (including the seed), from the evaluated prefix until the next edit in milliseconds. Use only intervals aligned to these prefixes. A replay cannot certify safety or display stability: require both separately, increased net saved keys and no additional wrong displays on a fixed held-out set before rollout.

`lmsuggest eval <history-file>` uses an isolated in-memory history. Plain UTF-8 commands are replayed in file order. Extended Zsh records (`: timestamp:duration;command`) are sorted by timestamp, preserving file order on ties. Mixed files must have nondecreasing known times. The duration is not an exit code. Only the prefix is supplied to the predictor; the line is added to history **after** scoring. The prefix ends just before the final shell word, or after the first character for a single word (empty for a single character).

Use a sanitized file. The usual sensitive-line and multiline import filters apply, but the file does not identify paused sessions or custom exclusions. Replay assumes one project and session, successful typed commands, and no changes in time between undated entries. It does not inspect the current filesystem, aliases or installed commands. `lmsuggest eval --synthetic` separately replays a fixed trace with exit codes, fresh identifiers, changing table columns, tied names and suppression checks, including accepted, edited and failed argument transfers. Neither mode executes history lines or prints them.

The three baselines are prefix history (`history`), successful successors of the exact preceding successful command ranked by frequency (`previous`), and history with transition bonuses and recent context (`context`). Add `--llm` to compare the previous automatic policy (`context+llm`) and the default miss-only policy (`fallback`). History contains no manual requests or keystroke times. `--next-ms N` simulates the next edit (default 500 ms). Without a model, eligible calls are estimates only.

Replay shares the daemon's inference worker, but uses an isolated history. Each eligible legacy request is measured once and the reply and timing are shared on common misses. `calls` counts requests per policy, `mean_ms` includes the 150 ms nonempty-prefix debounce, and `late` counts replies at or past the deadline. Edits during debounce prevent calls. Late replies contribute neither hits nor wrong displays. Timings include actual queueing, not independent cold starts.

The synthetic trace also requests an alternative after an incorrect package suggestion. `Explicit requests` reports this separately from automatic calls, without debounce. Savings charge two keys to request, two per cycle and one to accept. A reply can only append, not displace a visible result.

The groups overlap: `unseen-arg` means the last argument has never appeared as an argument to that command, `after-failure` uses the previous exit status, and `ambiguous` means the context method tied for first. `top1` counts correct automatic suggestions; `top3` includes manually reachable choices. Both denominators exclude suppression-only checks. `shown` is automatic displays over all cases, and `wrong` counts incorrect automatic displays, including on suppression checks. `saved_keys` compares estimated savings with remaining characters, charging one key to accept and two per cycle (including revealing a tie). Savings never go below zero because the user could type instead. `llm_only` counts additional top-three matches missed by all three baselines. These are replay matches, not acceptance rates.

## Conditional generation: challenge-v1

`eval --challenge dev` and `eval --challenge test` replay separate fixed sequences, each from empty in-memory history. Unlike `--corpus` these go through normal ranking and automatic generation on eligible misses. Unlike `--synthetic` they never request a legacy comparison or a manual alternative that could warm the model. They do not load personal history, inspect the current filesystem for candidates or execute the examples.

The development sequence has a JSON revision, a missing compiler, a competing runner and an ambiguous queue. The final sequence has a Git diff, missing Python package, archive, unfamiliar ticket system, typo recovery, changed file, worker, region, deployment, ambiguous batch and unsafe operator. The preceding commands, status, output, prefix and intended continuation are fixed in `Replay::challenge`. A successful target enters history only after scoring; the two suppression probes have no target. The split is by workflow, not by prefixes. Cases were fixed before evaluating terllm; no model outputs were used to select them.

Read `fast` as the actual `personal` ranking before the deadline: `late` means the ranking missed the deadline, `miss` means no candidate, `wrong-first` means a lower reachable answer, `outside-top3` means a displayed choice but no reachable answer. `suppressed` and `false-display` grade no-target probes. `eligible` indicates whether a conditional call could start before the next edit; `calls` counts actual requests, zero without `--llm`. On this build the development baseline was 0/3 top-one, 1/3 top-three, 1/4 shown, one wrong display and 1/20 keys saved.

### Held-out run

Linux x86-64, Core i5-12600H, release build, CPU only, four generation threads, llama.cpp `llama-server` b12977 (`1579b0254`), terllm v5 Q4_K_M (SHA-256 `e9cf11a99695027566b38b85945d42e05917c25182ab028f0efbaa622d61df97`). One pass over `test`, no training or parameter tuning. The next edit was **simulated at 500 ms**, not observed. Do not pool these results with the older lxask PoC below.

| Policy | Top 1 | Top 3 | Shown | Wrong | Net keys | Calls | Gained / lost | Timely / late correct |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| personal | 2/9 | 3/9 | 5/11 | 3 | 16/65 | 0 | 0 / 0 | 2 / 0 |
| personal+llm | 4/9 | 5/9 | 7/11 | 3 | 19/65 | 4 | 2 / 0 | 4 / 0 |

The first inference including model startup took 225 ms; the next three averaged 106 ms. Mean request time including debounce and ranking was 286 ms; none missed the simulated edit. Two of four calls added no top-one hit. The wrong region leader and two outside-top-three cases triggered **no** inference, so all three wrong displays remained. Both suppression probes stayed hidden. The extra three estimated keys are not an acceptance rate or evidence for changing defaults. Real edit intervals and generalization to other workflows remain unmeasured. This model generates only; it was not used for selection.

To reproduce with an existing verified file and a fresh daemon, set `LMSUGGEST_LLAMA_SERVER` if needed and run from the repository root:

```sh
cargo build --locked --release
(
  set -e
  export LMSUGGEST_MODEL=/absolute/path/terllm-v5-q4_k_m.gguf
  export LLAMA_ARG_N_GPU_LAYERS=0 LLAMA_ARG_THREADS=4
  state=$(mktemp -d)
  export LMSUGGEST_HOME=$state
  bin=target/release/lmsuggest
  trap '"$bin" stop; rm -rf -- "$state"' EXIT
  "$bin" eval --challenge dev
  "$bin" eval --challenge test
  "$bin" start
  "$bin" eval --challenge test --llm --next-ms 500
)
```

### Fast current-target comparison

On the same release CPU, without a model, `eval --challenge dev` went from 0/3 to 1/3 first hits, one wrong to zero, and 1 to 5 net keys. `test` went from 2/9 to 4/9 (+2, −0), top-three misses from six to five, wrong displays from three to one and net keys from 16 to 25. The latest single `active:` or `target:` value resolved region and deploy; ticket remained outside. These known regression cases are not new independent validation. `rank_us` excludes shell display. In two isolated Zsh PTYs with the same frequent north history, 20 `region use ` edits each, median/p95 display was 1.07/2.10 ms without output and 1.17/1.31 ms with `active: south`. This compares available evidence, not binary speed.

### Read-only Git completion

Without a model (500 ms), adding the Git verb fallback moved `test` from 7/9 to 8/9 first hits and 38 to 40 net keys, with zero wrong displays before and after. `dev` stayed at 3/3, zero wrong and 17 net keys. These are fixed regression cases, not independent validation.

### Build artifacts

On the same model-free challenge, archive listing completion raised `test` from 8/9 to 9/9 first hits and from 40 to 56 net keys out of 65. `dev` stayed at 3/3 and 17 net keys. Both splits retained zero wrong displays. Replay checks the reported relative path without consulting the current filesystem; the live Zsh test also checks file existence.

### Recovery from diagnostics

With no model and a 500 ms simulated deadline, `eval --challenge dev` improved from 2/3 to 3/3 first hits and 13 to 17 net keys; `test` improved from 5/9 to 7/9 and 33 to 38 net keys. Neither split lost a hit or introduced a wrong display. These are known regressions, not new holdouts. The Python install case starts **after** the user has typed the install operation.

`cargo test --release --locked --bin lmsuggest recovery_replay -- --nocapture` compares another 12 probes with and without the immediate failure as a source, retaining the same history. Four gained, none lost, wrong displays fell from three to zero, and estimated net keys rose from zero to 18. In `PROFILE=release python3 tests/shell.py --latency`, 20 Zsh edits of `command -v r` after a missing executable diagnostic had median/p95 display 0.85/1.00 ms; the same completion from history after `true` measured 0.96/1.22 ms. This compares two sources, not two binaries.

### Structured output

`cargo test --release --locked --bin lmsuggest structured_replay -- --nocapture` measures one fast ranking per isolated case. Cold JSON and label: 2/2 top three, zero wrong, 120 and 105 µs. After two successful distinct examples, JSON and reordered table: 2/2 top three, zero wrong, 83 and 77 µs. In challenge-v1 without a model, orbit and ticket became first hits: development 2/3 and test 5/9, zero wrong on both, 13 and 33 net keys. These small fixed samples do not measure adoption.

A single flat JSON record with one safe scalar field can suggest a value on a matching tool operation. Learning requires flat records with consistent keys. Once confirmed, the mapped key must appear exactly once per record, but unrelated fields may vary or contain nested data. Malformed JSON supplies no fields. JSON field selectors are hashed separately from table headings.

## Independent workflows: challenge-v2

The first pass used the unchanged predictor at `ddf47c79c0`, Linux x86-64, release, no LLM, simulated next edit at 500 ms. Before measuring, we fixed each preceding command, exit status, synthetic output, prefix and exact target (empty for required silence) in `Replay::challenge`. We split whole workflows, not prefixes. Development covers lease renewal, a Git tag, a port conflict and two mirrors. Final cases cover nested job receipts, volume IDs, Git stashes and merge conflicts, wheels, container images, permissions and npm lock failures. Two equally plausible snapshots or archives require silence.

```sh
cargo build --release --locked
for split in v2-dev v2-test; do
  LMSUGGEST_HOME=/dev/null/state target/release/lmsuggest eval --challenge "$split" --next-ms 500
done
```

Each process starts with empty in-memory history, never executes the examples and observes successful targets only after scoring. The `personal` row names the ranking policy, not a user's data. Top-one and top-three exclude silence probes; display rate includes them. Net keys deduct acceptance and cycling costs from remaining typing as in chronological replay.

| Split | First | Top three | Wrong displays | Shown | Net keys / remaining |
|---|---:|---:|---:|---:|---:|
| Development | 1/3 | 1/3 | 1 | 2/4 | 4/15 |
| Final | 1/8 | 1/8 | 1 | 2/10 | 2/90 |

Only the volume ID was correct on the final split. The container image drew a wrong suggestion, six targets had no candidate, and both ambiguous inputs stayed silent. This small synthetic sample is separate from challenge-v1 and live adoption statistics. After tuning against these published cases, treat them as regressions, not fresh evidence of generalization.

## Paired generation and selection

With a fresh private daemon configured for ChatML, run `lmsuggest eval --combined 800 750 --next-ms 500`. Unlike `--select --lookahead-ms`, this includes generation lookahead. `paired-v1` uses six fixed, independent test sessions with earlier commands only, no fitting, no user history and no execution. Each has a frequent blank-line successor so ordinary ChatML blank generation does not already cover it. Three inputs arrive in one edit; three type `print` then a space with a reachable selector boundary. The space is the scored edit in those cases.

Simulated: 800 ms until typing, 750 ms selector preparation lead, 500 ms until the next edit. Each distinct request runs once; all policies share its measured response and service time. A cancelled result is unusable. Conservatively reserve the single slot until its measured completion, overlapping debounce with waiting. Actual cancellation may free the slot sooner. Selection must finish strictly before the boundary. Invalid and late selections don't change the visible order. Calls below are simulated launches, not independent measurements of each policy's cache behavior. Gains/losses are timely top-one differences against fast. Top three includes reachable manual choices. Generation-only models are unsupported; a missing daemon is not a zero score.

Linux x86-64, i5-12600H, CPU only, four threads, release, b12977, lxask round4 Q4_K_M (same checksum as below). Measured 11 requests: first including startup 1841.842 ms, remaining mean 517.175 ms.

| Policy | Top 1 / 3 | Display | Wrong | Net keys | Calls | Cancelled | Gained / lost |
|---|---:|---:|---:|---:|---:|---:|---:|
| Fast | 2 / 3 | 4/6 | 2 | 14 | 0 | 0 | 0 / 0 |
| Conditional | 2 / 3 | 4/6 | 2 | 14 | 2 | 0 | 0 / 0 |
| + generation lookahead | 2 / 3 | 4/6 | 2 | 14 | 7 | 1 | 0 / 0 |
| + selection | 1 / 3 | 2/6 | 1 | 12 | 5 | 1 | 0 / 1 |
| + both | 1 / 3 | 2/6 | 1 | 12 | 10 | 2 | 0 / 1 |

Both launched six idle generations and three selections. No generation was reused; two selections abstained and one was late. **Do not enable by default**: fewer estimated savings despite fewer wrong displays. These timings are not measured user edit intervals or evidence of adoption.

## Why generation lookahead misses
With `LMSUGGEST_STATS=1` and `LMSUGGEST_LOOKAHEAD=1`, `lmsuggest stats --lookahead` sums counters across active shells. No lines, outputs or counters are written to disk for this diagnostic. Pause, clear or disconnect discards that shell's counts. Count eligible execution boundaries with a blank prediction, including ordinary ChatML blank generation. `ineligible` means no allowed job or worker, `cancelled` invalidation before the first edit, `late` queued or running at the edit (not necessarily started), `fast` a nonempty fast ranking, `mismatch` no usable reply for the prefix, safety policy or context, and `reused` a cache hit, not an acceptance. Outstanding work is not a completed outcome.

Run `lmsuggest eval --lookahead-study 800 --next-ms 500` on a private daemon. `idle-v1` seeds repeated successors and probes unfamiliar tasks, repeated history, a changed directory, pre-launch interruption and an SSH exclusion. No ordinary blank misses. Compare the current four-event window with only the latest event (`focused`), alternating query order after warmup. A single measured typed fallback is shared across policies, charging the slot until measured completion as above. Deadlines and preemption are simulated. The disabled control still permits normal typed generation. Gains/losses are against that control.

Same lxask CPU setup as paired-v1, 19 measured requests after warmup. Counts are per nine first edits.

| Policy | Timely correct | Gained / lost | Wrong | Net keys | Calls | Ineligible / cancelled / late / mismatch / fast / reused |
|---|---:|---:|---:|---:|---:|---|
| Disabled | 3 | 0 / 0 | 1 | 19 | 5 | 9 / 0 / 0 / 0 / 0 / 0 |
| Current | 3 | 0 / 0 | 1 | 19 | 12 | 1 / 1 / 1 / 3 / 3 / 0 |
| Focused | 3 | 0 / 0 | 1 | 19 | 12 | 1 / 1 / 0 / 4 / 3 / 0 |

In the real Zsh procedure below (20 lxask trials, two blank prompts per trial), 18 opportunities were ineligible and 22 still pending at the edit; only three slot launches were observed. No reuse. Current vs disabled paired added echo p95 was 0.77 ms (`z`) and 0.76 ms (space); fast display p95 was 3.23 ms. With inference stopped, fast input remained usable; after resume and a barrier, neither a delayed alternative nor a request for a replaced buffer changed the expected ghost text. The replacement probe requires a fresh request and an observed in-flight slot. **Keep focused offline**: no timely gain and its own interactive latency is unmeasured.

## Selection and abstention
Run `lmsuggest eval --selection-study dev 750` and then `lmsuggest eval --selection-study test 750` on separate private ChatML daemons. Generation-only terllm is unsupported. `selector-v1` fixes two safe history alternatives per boundary: development uses build jobs, final evaluation uses fleet services with disjoint identifiers. Both cover a correct and incorrect leader, an outside target, a tie, no active target and an injected instruction. No tuning on test. These are controlled ranking snapshots, not retrieval or adoption measurements.

The evidence prompt asks for a unique match to the active target rather than the most likely command. Same JSON, separate passes with identical warmup and case order, 150 ms debounce included in the simulated 750 ms lead. Only an in-range index or exact `ABSTAIN` before the boundary can change the result. Ties bypass inference and stay hidden. A correct abstention needs an absent or unreachable target; an abstention keeps manual choices. Changes count actual promotions, not confirmations, abstentions or timeouts. Gains and losses compare automatic top-one hits against fast.

Same lxask CPU setup as paired-v1. Six events per split, five calls per selector. No invalid replies or promotions in either split.

| Split / policy | Correct | Gained / lost | Correct / all abstentions | Wrong | Net keys | Late |
|---|---:|---:|---:|---:|---:|---:|
| Both splits, fast (each) | 2 | 0 / 0 | 0 / 0 | 3 | 22 | 0 |
| Dev / current | 1 | 0 / 1 | 2 / 4 | 0 | 18 | 1 |
| Dev / evidence | 1 | 0 / 1 | 2 / 4 | 0 | 18 | 1 |
| Test / current | 2 | 0 / 0 | 2 / 3 | 0 | 20 | 1 |
| Test / evidence | 1 | 0 / 1 | 2 / 4 | 0 | 18 | 1 |

Both selectors hid the incorrect leader rather than rescuing the second choice. The evidence prompt also hid the correct answer under injection. **No rollout**: fewer incorrect displays but fewer saved keys. In the real Zsh procedure, current selection affected 9/20 displays; added echo p95 was 0.55 ms (`z`) and 0.48 ms (space), fast display p95 3.11 ms. In addition to the generation probes, the benchmark stopped an in-flight selector before the space, verified the fast suffix at that boundary and confirmed it remained unchanged after resume and a barrier. The alternative prompt is offline only.

## Real-model Zsh latency

Run this opt-in benchmark separately from ordinary shell tests. Supply the actual files (no model download); set `LMSUGGEST_LLAMA_SERVER` to the absolute executable if not on `PATH`. It needs Git, Zsh, Python 3 and the b12977 slot log format. It starts a private daemon and a fresh interactive shell per condition. Only synthetic input and history are used. No model answer is accepted or executed.

```sh
cargo build --locked --release
PROFILE=release python3 tests/model_latency.py \
  /absolute/path/terllm-v5-q4_k_m.gguf /absolute/path/lxask-round4-Q4_K_M.gguf --trials 20
```

The control for each model disables **both optional features**, not normal inference. ChatML can already generate on blank-line misses. Only ChatML runs the selector. The isolated Zsh 5.9 PTY uses `TERM=xterm-256color`, no highlighting or nested capture, and opt-in display statistics. Same hardware, engine and CPU settings as challenge-v1; the ChatML file is lxask round4 Q4_K_M (SHA-256 `023ee206403c7fc96a9be13e1aec761dd798d73c6d2f876a6c09c392dbf9cbc5`). Cold and warm times are two fixed `check-llm` probes before the trials; cold includes process startup, not necessarily cold filesystem caches.

The original latency samples below used `git sta`; current runs use `git s` to keep the probe a fast-path miss after the Git fallback was added.
Each trial runs `git diff` in the same empty working directory, waits 50 or 500 ms, types `git sta` to probe reuse, then clears it and executes `true`. After 40 ms, time one `z` until echoed. Separately time Ctrl+U plus `print` until `cobalt-item` first arrives as ghost text. After 200 or 750 ms, send a space: this is when a prepared selection can take effect. Time both the echoed space and the first complete redrawn suffix (`cobalt-item` or `amber-item`) from that keypress. A hidden suggestion has no display latency, not zero latency. Short and long leads alternate. Added echo time subtracts the corresponding control trial, not the control percentile. This is a sequential comparison, not simultaneous paired load.

Calls count actual single-slot task launches, excluding the probes. A task still running at the next sampled edit counts once as overdue; this excludes work cancelled before launch and does not imply that every finished answer was valid. Display counts come from `stats` for `lookahead` and `selected`, not model responses or user acceptances. An invalid answer, abstention or mismatched prefix need not yield a display.

After the trials, drain the worker, freeze the private inference server, type `print ` and explicitly request an alternative with Ctrl+X Ctrl+L. Verify the buffer and visible suffix while inference is stopped, resume the server and wait for a separate `check-llm` barrier. Require evidence of two launched and completed inference tasks in the server log, then verify the original suffix is still displayed. No evidence means no stability verdict.

Results for 20 trials per condition. Timings in ms, median / nearest-rank p95. All 20 word boundaries in each condition produced a visible suffix.

| Model / enabled options | `z` echo | Added `z` | `print` display | Space echo | Added space | Display after space |
|---|---:|---:|---:|---:|---:|---:|
| terllm / neither | 1.19 / 1.60 | — | 2.69 / 3.53 | 1.26 / 1.52 | — | 2.27 / 2.71 |
| terllm / lookahead | 1.20 / 1.43 | −0.02 / 0.35 | 2.46 / 3.39 | 1.29 / 1.55 | −0.03 / 0.39 | 2.24 / 2.77 |
| lxask / neither | 1.13 / 1.31 | — | 2.39 / 2.99 | 1.16 / 1.40 | — | 2.17 / 2.52 |
| lxask / lookahead | 1.19 / 1.66 | 0.11 / 0.57 | 2.47 / 3.37 | 1.29 / 1.49 | 0.12 / 0.62 | 2.32 / 2.59 |
| lxask / selection | 1.32 / 1.55 | 0.23 / 0.47 | 2.63 / 3.47 | 1.20 / 1.63 | 0.11 / 0.75 | 2.22 / 2.58 |
| lxask / both | 1.17 / 1.46 | 0.06 / 0.58 | 2.34 / 3.29 | 1.16 / 1.63 | 0.08 / 0.60 | 2.11 / 2.78 |

“Late” counts launched tasks still in flight at an edit, not late correct answers as in replay. Dashes mark disabled or unsupported features.

| Model / enabled options | Probe cold / warm (ms) | Calls | Late | Lookahead shown | Selector shown |
|---|---:|---:|---:|---:|---:|
| terllm / neither | 319 / 14 | 0 | 0 | — | — |
| terllm / lookahead | 349 / 18 | 2 | 0 | 0/20 | — |
| lxask / neither | 1004 / 129 | 3 | 3 | — | — |
| lxask / lookahead | 1264 / 127 | 3 | 2 | 0/20 | — |
| lxask / selection | 956 / 106 | 22 | 12 | — | 9/20 |
| lxask / both | 1127 / 107 | 22 | 11 | 0/20 | 9/20 |

All six stopped-server and delayed-alternative checks passed. On this trace p95 added echo stayed below 5 ms and p95 fast display within 30 ms. Negative differences are not evidence of acceleration. Repeated commands can develop fast transitions: only two tasks launched with terllm lookahead and no lookahead suggestion was displayed. This is not a sustained-load result. Selection supplied 9 of 20 displays at the tested boundary in each enabled condition; it need not have changed the leader or improved correctness. No rollout decision follows from these measurements.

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
