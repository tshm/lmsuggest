# Build an independent predictor using lxask's inference stack

Unlike lxask's natural-language command generation, input prediction cannot make users wait for keystrokes. Rather than extending lxask itself, reuse its model and inference stack, combining fast suggestion generation from history, recent arguments, and the filesystem with asynchronous LLM inference. Support Zsh first, and separate input-line manipulation and display from shell-independent prediction logic.

## Prediction scope

Suggest the entire command line when the input is empty, and a continuation once the user has started typing. Do not correct text already entered, and show nothing when evidence is weak. Display suggestions as ghost text; incorporate only the portion the user explicitly accepts. Acceptance must not execute the command.

## Suggestion generation and ranking

To support unfamiliar CLIs, extract and use context entities with known types, sources, and acquisition times from history, arguments, output, and other context. Limit command-specific rules to common patterns.

LLMs are not needed for baseline ranking. Use them to generate suggestions and, when needed, evaluate their meaning. Natural-language command generation and input prediction require different capabilities, so for the PoC first evaluate lxask's existing model without additional training, while allowing it to be swapped for another GGUF model.
