# Shell Input Prediction

Predict what the user is likely to type next based on the current flow of work.

## Language

**Working context**:
Clues for predicting the next input, including the line being edited and cursor position, **execution results**, the contents and permissions of the working directory, Git state, available commands and aliases, and history.

**Current session**:
A sequence of work in the interactive shell the user is currently typing in. Work in another interactive shell is a separate session, even if it has the same project open.

**Same project**:
A working scope belonging to the same Git worktree. Outside Git, this applies only when the working directory is the same.

**Terminal output**:
Content displayed in the terminal while a command runs. This does not distinguish between stdout and stderr, and excludes content written only to files.

**Execution result**:
The command's exit status and, when available, its **terminal output**.

**Context entity**:
A value extracted from the **working context** with a known type, source, and time of acquisition. Examples include a directory name shown by the most recent `ls` or the destination specified in a recent `ssh` command.

**Work pattern**:
A recurring sequence of commands associated with a particular working location or with the success or failure of the preceding command.

**Suggestion**:
A string inferred from the **working context** that the user is likely to type next. If the input line is empty, this is an entire command line; if the user has started typing, it is the continuation.

**Lookahead**:
Preparing a **suggestion** after a command finishes, before the user starts typing the next input.

**Ghost text**:
A **suggestion** displayed overlaid on the input line that has not yet become part of the input.

**Acceptance**:
The user incorporates all or part of a **suggestion** into the line being edited. This is separate from executing the command.

**Preference comparison**:
Evidence that the user preferred one **suggestion** over another in the same list, from a successful execution after manual selection or correction of a full **acceptance**. A **dismissal** alone is not a comparison.

**Net saved keystrokes**:
In offline evaluation, the number of remaining characters the user could avoid typing, minus the keys needed to reveal, cycle to and accept the correct **suggestion**. Typing instead is always an option, so the estimate cannot be negative.

**Dismissal**:
The user explicitly rejects a **suggestion**. This is distinct from continuing to type without selecting the suggestion.

**Pause**:
Stopping collection of new work and input prediction until resumed. Unlike **dismissal**, this does not reject just one suggestion.
