use std::process::Command;

#[test]
fn independent_workflows_have_disjoint_reports_without_user_state() {
    let run = |split: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lmsuggest"))
            .args(["eval", "--challenge", split, "--next-ms", "0"])
            .env_clear().env("PATH", "").env("LMSUGGEST_HOME", "/dev/null/state")
            .output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let dev = run("v2-dev");
    let test = run("v2-test");
    assert!(dev.contains("Dataset=challenge-v2 split=dev"));
    assert!(test.contains("Dataset=challenge-v2 split=test"));
    assert!(dev.contains("case=lease ") && !dev.contains("case=stash "));
    assert!(test.contains("case=stash ") && !test.contains("case=lease "));
    // At zero budget both splits miss every target; abstentions aren't targets.
    assert!(dev.contains("all\tpersonal\t4\t0/3\t0/3\t0/4\t0\t0/"));
    assert!(test.contains("all\tpersonal\t10\t0/8\t0/8\t0/10\t0\t0/"));
}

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
