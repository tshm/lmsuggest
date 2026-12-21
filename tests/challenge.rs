use std::process::Command;

#[test]
fn challenge_separates_recoverable_misses_from_blocked_generation() {
    let run = |split: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_lmsuggest"))
            .args(["eval", "--challenge", split])
            .env("LMSUGGEST_HOME", "no-user-state")
            .output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    let dev = run("dev");
    assert!(dev.contains("case=orbit fast=miss eligible=true calls=0"));
    assert!(dev.contains("case=runner fast=wrong-first eligible=false calls=0"));
    assert!(dev.contains("case=queue fast=suppressed eligible=false calls=0"));
    let held = run("test");
    assert!(!held.contains("case=orbit"));
    assert!(held.contains("case=deploy fast=outside-top3 eligible=false calls=0"));
    assert!(held.contains("case=worker fast=correct eligible=false calls=0"));
    assert!(!held.contains("personal+llm\t"));
    let bounded = Command::new(env!("CARGO_BIN_EXE_lmsuggest"))
        .args(["eval", "--challenge", "dev", "--next-ms", "150"])
        .output().unwrap();
    assert!(String::from_utf8(bounded.stdout).unwrap().contains("case=orbit fast=miss eligible=false"));
}
