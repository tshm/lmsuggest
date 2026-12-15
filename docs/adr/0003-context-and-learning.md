# Separate working context from long-term learning

Use execution results, regardless of command, to predict arguments that may appear only in recent errors or listings. However, raw output need not be saved to learn work patterns across sessions. Use command frequencies and transitions, considering working location and success or failure, along with suggestion acceptance and dismissal, for ranking; do not retrain the model. Simply continuing to type does not count as dismissal.

## Reference scope

- Truncate long output and exclude content from interactive applications and sensitive output. Do not read environment variable values by default. Pass inference only the information needed for the current input.
- Prioritize the current session and also consult other sessions from the same project. Do not share raw output from unrelated sessions.

## Resolving conflicting suggestions

Given the text already entered, prioritize relevant execution results from the current session, the current filesystem and project state, work patterns from sessions in the same project, overall history, and the model's general knowledge—in that order. Choose execution results based not only on recency but also on relevance to the input. For example, after a failed connection followed by an unrelated check, `ssh-copy-id ` should prioritize the destination from the failed connection over the destination used most frequently in the past.
