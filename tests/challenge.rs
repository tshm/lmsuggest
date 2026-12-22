use std::process::Command;

#[test]
fn challenge_separates_recoverable_misses_from_blocked_generation() {
    let run = |split: &str, deadline: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_lmsuggest"))
            .args(["eval", "--challenge", split, "--next-ms", deadline])
            .env("LMSUGGEST_HOME", "no-user-state")
            .output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    let dev = run("dev", "500");
    assert!(dev.contains("case=orbit fast=correct eligible=false calls=0"));
    assert!(dev.contains("case=runner fast=correct eligible=false calls=0"));
    assert!(dev.contains("case=queue fast=suppressed eligible=false calls=0"));
    let held = run("test", "500");
    assert!(!held.contains("case=orbit"));
    for case in ["region", "deploy", "ticket", "retry", "package", "diff", "artifact"] {
        assert!(held.contains(&format!("case={case} fast=correct eligible=false calls=0")));
    }
    assert!(held.contains("case=worker fast=correct eligible=false calls=0"));
    assert!(!held.contains("personal+llm\t"));
    assert!(run("dev", "150").contains("case=repair fast=correct eligible=false"));
    assert!(run("test", "0").contains("case=worker fast=late eligible=false calls=0"));
}
