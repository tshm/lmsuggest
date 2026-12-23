const COMMANDS: &[(&str, &str)] = &[
    ("init zsh", "Print the Zsh integration script"),
    ("doctor", "Check shell, daemon, capture and local model status"),
    ("start", "Start the local daemon and print its socket path"),
    ("stop", "Stop the local daemon"),
    ("why", "Explain suggestions in the current initialized Zsh session"),
    ("patterns", "List learned patterns for this project"),
    ("forget-patterns", "Forget this project's learned patterns"),
    ("stats", "Show opt-in suggestion and correction statistics"),
    ("eval", "Replay predictions or evaluate offline training"),
    ("learn", "Grant or revoke consent for local learning"),
    ("adapter", "Inspect or switch personal model versions"),
    ("clear", "Erase prediction data and revoke learning consent; keep shell history and base models"),
    ("install-llm", "Set up llama-server and the model, then stop the daemon without reinstalling lmsuggest"),
    ("download", "Fetch and verify the default local GGUF model"),
    ("check-llm", "Start the daemon and test local inference"),
    ("update", "Update the installed lmsuggest binary"),
];

pub const EVAL: &str = "usage: lmsuggest eval HISTORY [--holdout N] [--edit-ms-file FILE | --next-ms N] [OPTIONS]
       lmsuggest eval --synthetic [--work MODE] [--next-ms N] [OPTIONS]
       lmsuggest eval --synthetic --work compare
       lmsuggest eval --challenge dev|test|v2-dev|v2-test [--llm] [--next-ms N]
       lmsuggest eval --combined IDLE_MS LEAD_MS [--next-ms N]
       lmsuggest eval --lookahead-study IDLE_MS [--next-ms N]
       lmsuggest eval --selection-study dev|test LEAD_MS
       lmsuggest eval --corpus [v2] [--llm] [--student FILE | --distill FILE [--licensed-teacher]]
       lmsuggest eval --lora [BASE_ID | --unseen]
       lmsuggest eval --preferences | --dpo
OPTIONS: [--llm] [--select] [--lookahead-ms N]. See lmsuggest eval --help.";

pub const LEARN: &str = "usage: lmsuggest learn lora|preferences|patterns on|off";
pub const ADAPTER: &str = "usage: lmsuggest adapter list|use VERSION|disable|rollback";

const REPLAY: &str = "HISTORY: sanitized history file; no terminal output or input provenance.
  --holdout N scores the last N eligible events (1..eligible count).
  --edit-ms-file supplies one interval per eligible event; --next-ms simulates
  a fixed next-edit delay instead (default 500 ms). Commands are not executed.
--synthetic: fixed events with output and exit codes. Only here, --work accepts:
  structure (sequences), embedding (verbs), sequence (ordered vectors), both,
  task (resumption), rules (requires --llm and ChatML). Vector modes use
  LMSUGGEST_VECTORS or fall back to structure. Use compare alone as shown above.
OPTIONS for HISTORY and --synthetic:
  --llm uses a running daemon with a local GGUF and llama-server.
  --select also needs a running daemon with ChatML, even without --llm.
  Standalone selection falls back to fast predictions if unavailable;
  terllm only generates.
  --lookahead-ms requires --llm or --select; with --select it simulates prefix lead.
--challenge: dev/test replay challenge-v1; v2-dev/v2-test replay independent
  development/final workflows. Synthetic output only; commands are not run.
--selection-study: compare fast and two selection prompts before a word boundary.
  Requires a running ChatML model; generation-only terllm is unsupported.
--lookahead-study: compare disabled, current and last-event generation on fixed
  workflows. Requires a running local model. Reports aggregate reuse outcomes.
--combined: five policies on fixed workflows; requires a running ChatML daemon.
  IDLE_MS is time before typing, LEAD_MS from selector preparation to space.
  Unlike --select --lookahead-ms this also evaluates generation lookahead.
--corpus: independent synthetic teacher tasks, copy v1 by default or workflows v2.
  Use options in the order shown. --student reads a matching local int8 file;
  --distill writes a NEW file. --licensed-teacher requires a local ChatML model
  and verified rights to train and convert. No automatic installation.
--lora requires learn lora on. BASE_ID must match the configured base.
  --unseen requires a local Transformers LMSUGGEST_BASE and saves no adapter.
--preferences and --dpo require learn preferences on. Personal evaluations use
  consented local data, not HISTORY; training never activates a version.

Examples:
  lmsuggest eval ./history --holdout 100
  lmsuggest eval --synthetic --work task
  lmsuggest eval --challenge test --llm
  lmsuggest eval --corpus v2 --distill workflow.json
  lmsuggest eval --lora --unseen";

pub fn overview() {
    println!("usage: lmsuggest COMMAND [ARGS]\n       lmsuggest COMMAND --help\n");
    for (name, purpose) in COMMANDS { println!("  {name:<16} {purpose}"); }
}

pub fn usage_error(cmd: &str) -> String {
    let syntax = COMMANDS.iter().find(|(name, _)| *name == cmd).map_or("COMMAND [ARGS]", |c| c.0);
    format!("usage: lmsuggest {syntax} (see lmsuggest --help)")
}

pub fn detail(cmd: &str) -> Result<(), &'static str> {
    match cmd {
        "stats" => println!("usage: lmsuggest stats [[--periods] [--config] [--coverage] | --lookahead]\nBy source, UTC day and policy, model/adapter/work mode, or lookahead outcomes in active shells only.\nCombine --periods --config for daily configuration and retrieval results.\n--coverage reports display rate and net keys per prediction request, including misses.\nRequires LMSUGGEST_STATS=1 before Zsh initialization for collection."),
        "eval" => println!("{EVAL}\n\n{REPLAY}"),
        "learn" => println!("{LEARN}\n\nConsent is prospective and separate for typed successes (lora), explicit\ncomparisons (preferences) and saved project templates (patterns). Turning a\npurpose off deletes its learning data and derived versions.\n\nExamples:\n  lmsuggest learn lora on\n  lmsuggest learn preferences off\n  lmsuggest learn patterns on"),
        "adapter" => println!("{ADAPTER}\n\nList compatibility and evaluation results. Use a positive, eligible VERSION\nwith matching consent and base. Disable selects the base; rollback swaps\nthe current and previous selections.\n\nExamples:\n  lmsuggest adapter list\n  lmsuggest adapter use 2\n  lmsuggest adapter rollback"),
        _ => {
            let (syntax, purpose) = COMMANDS.iter().find(|(name, _)| name.split_whitespace().next() == Some(cmd))
                .ok_or("usage: lmsuggest COMMAND --help (see lmsuggest --help)")?;
            println!("usage: lmsuggest {syntax}\n\n{purpose}");
        }
    }
    Ok(())
}
