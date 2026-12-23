use std::process::Command;

fn run(args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_lmsuggest")).args(args)
        .env_remove("HOME").env_remove("XDG_STATE_HOME").env_remove("LMSUGGEST_HOME")
        .env_remove("LMSUGGEST_MODEL").env_remove("LMSUGGEST_BASE")
        .env("PATH", "").output().unwrap();
    assert_eq!(out.status.code(), Some(if ok { 0 } else { 1 }), "{args:?}: {out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}

#[test]
fn help_needs_no_home_daemon_or_installed_tools() {
    let top = run(&["--help"], true);
    assert!(top.contains("COMMAND --help"));
    for cmd in ["init", "start", "stop", "doctor", "stats", "why", "patterns", "forget-patterns",
        "clear", "install-llm", "check-llm", "download", "update", "eval", "learn", "adapter"] {
        assert!(top.contains(cmd));
        let help = run(&[cmd, "--help"], true);
        assert!(help.contains(&format!("usage: lmsuggest {cmd}")), "{help}");
        if matches!(cmd, "eval" | "learn" | "adapter") { assert!(help.contains("Examples:")); }
    }
    let eval = run(&["eval", "-h"], true);
    for term in ["--work", "structure", "embedding", "sequence", "both", "compare", "task", "rules",
        "--synthetic", "--corpus", "--challenge", "--lookahead-ms", "--edit-ms-file", "--unseen",
        "learn lora on", "learn preferences on", "--licensed-teacher", "ChatML"] {
        assert!(eval.contains(term), "{term}");
    }
}

#[test]
fn invalid_arguments_show_scoped_usage_before_any_side_effect() {
    for args in [
        &["clear", "unexpected"][..], &["download", "extra"], &["init", "zsh", "bad"],
        &["install-llm", "extra"],
        &["stats", "--coverage", "--coverage"], &["stats", "--coverage", "--lookahead"],
        &["adapter", "use", "0"], &["learn", "lora", "maybe"], &["eval", "--synthetic", "--holdout", "1"],
        &["eval", "--synthetic", "--next-ms", "oops"], &["eval", "--synthetic", "--work", "typo"],
        &["eval", "--corpus", "v2", "--distill", "--help"], &["eval", "--lora", "--llm"],
        &["eval", "--synthetic", "--work", "compare", "--llm"], &["eval", "--challenge", "dev", "--select"],
        &["eval", "history", "--work", "task"], &["eval", "history", "--lookahead-ms", "1"],
    ] {
        assert!(run(args, false).contains(&format!("usage: lmsuggest {}", args[0])), "{args:?}");
    }
    assert!(run(&["unknown"], false).contains("usage: lmsuggest"));
}
