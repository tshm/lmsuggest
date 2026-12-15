# Share inference per user and keep prediction history separate

Connect terminals to a user-level daemon over a Unix domain socket, avoiding loading the same model separately for each terminal. Keep working context distinct per session, and load only one model. Unload the model after a period of inactivity.

## Long-term memory

Use existing shell history for initial suggestions, but history alone does not reveal the working directory, success or failure, or whether a suggestion was accepted. Use a local SQLite database for prediction, storing:

- Executed commands that do not meet exclusion criteria, along with execution time, working directory, and exit status
- Command transitions and statistics for suggestion acceptance and dismissal

Do not store raw terminal output or unexecuted input. In general, do not store context entities extracted from output either. To adapt to changing habits, reduce the influence of older history on ranking over time. Users must be able to delete prediction history.

Commands run while paused may still appear in Zsh's own history. Therefore, separate the initial history import from subsequent permitted execution events, and do not remove the marker indicating that the initial import is complete when restarting or deleting prediction history.
