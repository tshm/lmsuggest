# Related work: predicting the next shell argument

The closest Zsh comparison is **aish**. Using terminal output as context isn't unique. The opportunity for lmsuggest is to learn **which part of an unfamiliar command's output the user reuses**, without saving that output or requiring a model. This is a design proposal, not a measured improvement.

## What other tools do

| Tool | Mechanism worth comparing |
|---|---|
| [aish](https://github.com/oguzbilgic/aish#how-it-works) · [Zsh source](https://github.com/oguzbilgic/aish/blob/main/aish.plugin.zsh) | Predicts the next line and completes partial input from recent output, exit status, history and project files. Supports local Ollama. Outside tmux it uses `script` to write a session transcript. Users can request a prediction explicitly or disable automatic post-success requests. |
| [Warp Next Command](https://docs.warp.dev/agents/local-agents/active-ai/#next-command) | Combines recent input/output blocks with history enriched by Git branch, exit code and directory. Accepting fills the buffer; execution is separate. |
| [Hunch](https://github.com/DerekCorniello/hunch#how-this-compares) | Learns command templates, backs off to less specific contexts when evidence is sparse, and fills templates with previously executed commands. The distinction between predicting a pattern and supplying an actual value matters for new IDs. |
| [zsh-autosuggestions: `match_prev_cmd`](https://github.com/zsh-users/zsh-autosuggestions/blob/master/src/strategies/match_prev_cmd.zsh) | Among recent prefix matches, prefers one that followed the same preceding command. A stronger baseline than prefix search alone. |
| [McFly](https://github.com/cantino/mcfly#prioritization) | Ranks interactive history search using directory, recent commands, frequency, recency, previous selections and exit status. It solves recall, not extraction of unseen arguments. |
| [Fig's Docker spec](https://github.com/withfig/autocomplete/blob/master/src/docker.ts#L1-L64) | Uses separate generators for containers and images. For containers, it inserts the name but displays the image too. It runs formatted queries; lmsuggest could instead reuse an already observed result. |
| [extrakto](https://github.com/laktak/extrakto#readme) | Lets users search and insert text already on screen. This is a useful alternative to guessing when several rows look equally plausible. |

Two earlier studies suggest experiments, not accuracy targets. [Kayanuma and Hagiwara (2002), abstract](https://www.jstage.jst.go.jp/article/jfuzzy/14/5/14_KJ00001024028/_article/-char/ja/) describe predicting the command name and then helping with argument words from user history without requiring a detailed grammar per command. [Korvemaker and Greiner (2000), Tables 3–4 and §4.2](https://cdn.aaai.org/AAAI/2000/AAAI00-035.pdf) reported lower accuracy when always conditioning on two previous commands rather than one. Their historical UNIX traces and five-choice interface differ from inline completion. Keep an exact-history baseline instead of assuming more context helps.

## Experiments, in order

1. **Let the user resolve a tie.** When `docker ps` shows `api-1` and `api-2`, stay quiet at `docker logs `, but let the existing cycle key reveal the alternatives. A unique prefix can still select one automatically. Today [`select`](../src/daemon.rs) clears ties before [Zsh](../src/init.zsh) can cycle them. Keep only permitted candidates, never insert on reveal, and don't let a late model reply break the tie automatically.
2. **Learn a column, not a past value.** Suppose `jobsctl list` prints `ID NAME` followed by `841 api`, and the user runs `jobsctl show 841`. After repeated unambiguous matches on distinct IDs, prefer the `ID` column for `jobsctl show ` even when the next row is `927 worker`. The current [extractor](../src/predict.rs) picks the rightmost recognized header; [history ranking](../src/store.rs) scores whole lines. Start with a session-only count keyed by producer, consumer, argument position and column. Learn from successful executed commands, not a displayed guess. Skip ambiguous matches and missing columns. Don't persist output or rerun the producer. Preserve the [capture boundaries](adr/0004-terminal-capture.md).
3. **Measure where the model helps.** Compare model off, current behavior, and inference only when fast candidates are absent or explicitly requested. Distinguish insufficient evidence from a deliberate tie or safety rejection. Keep [visible suggestions stable](adr/0005-stable-suggestions.md). Count additional correct completions available before the next edit, incorrect suggestions, calls and latency, not just whether the model echoed a supplied answer.

## Evaluation gap

The [PoC evaluation](poc-evaluation.md) reports 10/10 correct with and without the model, including eight lines absent from initial history. The [harness](../src/daemon/evaluation.rs) asserts the fast answer before evaluating the model, so those cases cannot show it rescuing a fast miss. Keep them as regression checks. Add a separate chronological comparison with fresh IDs, reordered columns, multiple rows, unrelated intervening commands, stale results and cases where no suggestion is correct. Use synthetic traces rather than recording personal terminal output.

Report exact argument matches for unseen IDs, wrong automatic suggestions, coverage, and net keys saved including cycling. Separate automatic results from manually revealed candidates. Measure actual acceptance only through opt-in interaction, not replay.
