use std::process::Command;

fn corpus(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lmsuggest"))
        .args(["eval", "--corpus"]).args(args)
        .env("LMSUGGEST_HOME", "no-personal-state")
        .env("LMSUGGEST_MODEL", "terllm-offline.gguf")
        .output().unwrap()
}

#[test]
fn converted_student_handles_branching_and_abstention_without_overwriting() {
    let dir = std::env::temp_dir().join(format!("lmsuggest-student-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("model.json");
    let path = file.to_str().unwrap();
    let trained = corpus(&["v2", "--distill", path]);
    assert!(trained.status.success(), "{}", String::from_utf8_lossy(&trained.stderr));
    let report = String::from_utf8(trained.stdout).unwrap();
    assert!(report.contains("copy-v1 task=complete n=4 correct=4"));
    assert!(report.contains("workflow-f32 task=select n=12 correct=12"));
    let bytes = std::fs::read(&file).unwrap();
    assert!(!corpus(&["v2", "--distill", path]).status.success());
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    let again = corpus(&["v2", "--student", path]);
    assert!(again.status.success());
    for task in ["complete", "select", "abstain"] {
        let expected = format!("workflow-int8 task={task} n=12 correct=12");
        assert!(report.contains(&expected), "{report}");
        assert!(String::from_utf8_lossy(&again.stdout).contains(&expected));
    }
    let incompatible = corpus(&["--student", path]);
    assert!(incompatible.status.success());
    assert!(String::from_utf8_lossy(&incompatible.stderr).contains("Student unavailable"));
    assert!(String::from_utf8_lossy(&incompatible.stdout).contains("fast task=select n=2"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn workflows_are_split_before_grading_and_v1_remains_available() {
    let old = corpus(&[]);
    assert!(old.status.success());
    assert!(String::from_utf8_lossy(&old.stdout).contains("synthetic-copy-v1"));
    let result = corpus(&["v2"]);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let out = String::from_utf8(result.stdout).unwrap();
    assert!(out.contains("synthetic-workflows-v2"));
    for task in ["complete", "select", "abstain"] {
        for (split, n) in [("train", 18), ("validation", 6), ("test", 12)] {
            assert!(out.contains(&format!("split={split} task={task} verified={n} rejected=0")), "{out}");
        }
        assert!(out.contains(&format!("fast task={task} n=12")), "{out}");
        assert!(out.contains(&format!("llm task={task} NA")), "{out}");
    }
    // The two equal-ranked fields in each list are manual choices, not displays.
    assert!(out.contains("fast task=complete n=12 correct=0 shown=0 wrong=0 net_keys=0 abstain=12"));
    assert!(out.contains("fast task=abstain n=12 correct=0 shown=12 wrong=12"));
}
