# Hide latency with lookahead, and never silently replace a displayed suggestion

To let users type without waiting for local inference to finish, prepare the next suggestion as soon as a prediction-target command exits. If the user starts typing, reuse a lookahead result that matches the current input and discard stale results immediately. To prevent a last-moment mismatch on acceptance, do not automatically replace a displayed suggestion with a later one while the input remains unchanged.

## Display and interaction

If no suggestion is displayed, a later inference result may still be shown. Display only one suggestion at a time, and cycle through suggestions using an action separate from normal Tab completion. Use Right Arrow to accept the entire suggestion, Ctrl+Right Arrow to accept one word at a time, and Esc to dismiss it.

## Safety constraints

Do not suggest deletion or permission changes from an empty line. Only complete within the user's stated intent when they explicitly request such an operation. For deletion, complete only the target; for permission changes, complete both the permissions and target only when there is supporting evidence. Treat terminal output as untrusted data, not as instructions to the predictor.

## Response targets (not measured values)

- Added keystroke latency: under 5 ms; display a history- or rule-based suggestion within 30 ms.
- Start LLM inference for input-driven predictions after 150 ms without keystrokes. Do not apply this delay to lookahead after a command exits.
- Ideally generate suggestions with the LLM within 500 ms, but this is not a required pass condition for the PoC.
