# Separate terminal relay from prediction capture

Zsh hooks alone cannot capture arbitrary command output, and piping output changes terminal detection. Instead, relay terminal output through a PTY wrapper, and use a Zsh plugin to track command execution and exit status. Do not distinguish stdout from stderr, and do not read files written via redirection. Prediction must still work without the wrapper, using information other than output.

## Capture permission boundaries

- While typing: Checking immediately before execution is too late for inference on partially typed input. In ZLE, check for a leading space and pause state before sending a prediction request; do not parse or record input that meets either exclusion. Also respect the shell's history-exclusion settings.
- During execution: Disable PTY capture by default and enable it only during the execution of permitted commands. Do not capture prompts or input-line redraws, interaction with interactive applications or SSH destinations, or sensitive input and output. Continue relaying to the terminal even when capture is excluded.
- When paused: Stop capture and new requests, and cancel in-progress inference. Discard pending input and suggestions held by the predictor, and do not display results that arrive late. Do not clear the user's line being edited.

## SSH handling

A single PTY cannot distinguish identical strings displayed by the local SSH client for diagnostics and by the remote destination. Do not use SSH terminal output for prediction, whether before or after authentication; infer destinations from locally specified arguments and success or failure instead. Do not conclude that authentication failed based solely on exit status 255.

## Boundary between sessions

Work may differ across worktrees even in the same repository. Treat sessions as belonging to the same project only when they share a Git worktree root; outside Git, they must share the same working directory.
