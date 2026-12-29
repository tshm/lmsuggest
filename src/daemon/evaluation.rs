use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn scenarios() {
    compare(false);
}

#[test]
#[ignore = "requires an installed GGUF model and llama-server"]
fn compare_model() {
    compare(true);
}

fn compare(with_model: bool) {
    let root =
        std::env::temp_dir().join(format!("lmsuggest-{}-{}", std::process::id(), with_model));
    fs::create_dir(&root).unwrap();
    let cwd = root.to_str().unwrap();
    let mut model = model::Model::new(Default::default());
    let mut samples = Vec::new();
    let mut scores = [[0usize; 5]; 3];
    let mut count = 0;
    let mut model_hits = 0;
    let mut model_ms = Vec::new();
    let mut eval = |cmd: &str, status: i32, output: &str, input: &str, expected: &str| {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let event = Event {
            command: cmd.into(),
            status,
            output: output.into(),
            age: 0,
            same_session: true,
            distance: 1,
            incomplete: false,
            cwd: cwd.into(),
        };
        let stamp = now();
        for (line, previous) in [
            ("echo hello", None),
            ("ssh production", None),
            ("uv run pytest", Some("uv sync")),
            ("uv run pytest", Some("uv sync")),
        ] {
            let seed = Event {
                command: line.into(),
                status: 0,
                output: String::new(),
                cwd: cwd.into(),
                age: 0,
                same_session: true,
                distance: 1,
                incomplete: false,
            };
            db.record(&seed, cwd, previous, stamp, None, None).unwrap();
        }
        let ctx = Context {
            input,
            cwd: Some(cwd),
            recent: &[event],
            aliases: "",
            commands: "",
        };
        // These scenarios measure automatic suggestions, not manual cycling.
        let mut base = vec![];
        db.rank(&mut base, input, "", None, stamp).unwrap();
        select(&mut base, input);
        if tied(&base) {
            base.clear();
        }
        let start = Instant::now();
        let mut fast = predict::candidates(&ctx);
        db.rank(&mut fast, input, cwd, (status == 0).then_some(cmd), stamp)
            .unwrap();
        select(&mut fast, input);
        let manual = tied(&fast);
        if manual {
            fast.clear();
        }
        samples.push(start.elapsed().as_micros());
        assert_eq!(
            fast.first().map_or("", |c| c.line.as_str()),
            expected,
            "{cmd} -> {input}"
        );
        let mut combined = fast.clone();
        if with_model && !manual {
            let start = Instant::now();
            let reply = model
                .generate(prompt(&ctx, &fast), input, &AtomicBool::new(false))
                .unwrap();
            let ms = start.elapsed().as_millis();
            model_ms.push(ms);
            println!("{cmd} / {input:?}: model {ms}ms, {reply:?}");
            let c = llm(reply);
            model_hits += usize::from(!expected.is_empty() && c.line == expected);
            if model_allowed(input, &c) && !combined.iter().any(|x| x.line == c.line) {
                combined.push(c);
            }
        }
        if expected.is_empty() {
            assert!(combined.is_empty(), "{cmd} -> {input}: {combined:?}");
            return;
        }
        count += 1;
        for (s, items) in scores.iter_mut().zip([base, fast, combined]) {
            let hit = items.first().is_some_and(|c| c.line == expected);
            s[0] += usize::from(hit);
            s[1] += usize::from(items.iter().take(3).any(|c| c.line == expected));
            s[2] += usize::from(!items.is_empty());
            let remaining = expected[input.len()..].chars().count();
            if hit {
                s[3] += Outcome::at(0).saved_keys(remaining);
            }
            s[4] += remaining;
        }
    };
    eval("echo hello", 0, "hello", "echo h", "echo hello");
    eval(
        "ssh user@staging",
        255,
        "",
        "ssh-copy-id ",
        "ssh-copy-id user@staging",
    );
    eval("ssh user@staging", 0, "", "ssh ", "ssh user@staging");
    eval("ssh user@staging", 255, "", "", "");
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("README.md"), "").unwrap();
    eval("ls", 0, "src README.md", "cd ", "cd src/");
    eval("git clone https://example.org/src.git", 0, "", "", "cd src");
    fs::create_dir(root.join("private")).unwrap();
    fs::set_permissions(root.join("private"), fs::Permissions::from_mode(0o600)).unwrap();
    eval("ls", 0, "src private README.md", "cd ", "");
    eval(
        "cd private",
        1,
        "permission denied",
        "chmod ",
        "chmod u+x private",
    );
    eval("cd missing", 1, "no such file", "chmod ", "");
    eval(
        "git branch",
        0,
        "* main\n  feature/search",
        "git switch ",
        "git switch feature/search",
    );
    eval(
        "docker ps",
        0,
        "CONTAINER ID   NAMES\n123 abc api-7",
        "docker logs ",
        "docker logs api-7",
    );
    eval("uv sync", 0, "", "", "uv run pytest");
    eval(
        "inventory list",
        0,
        "NAME\nworker-8fb9",
        "inventory show ",
        "inventory show worker-8fb9",
    );
    fs::set_permissions(root.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(root).unwrap();
    for (mode, s) in ["history", "context", "model"]
        .iter()
        .zip(scores)
        .take(if with_model { 3 } else { 2 })
    {
        println!(
            "{mode} n={count} top1={} top3={} covered={} saved={}/{}",
            s[0], s[1], s[2], s[3], s[4]
        );
    }
    if with_model {
        println!("raw model matches {model_hits}/{count}");
        let cold = model_ms[0];
        model_ms.sort_unstable();
        println!(
            "model cold {cold}ms, median {}ms, max {}ms, within 500ms {}/{}",
            model_ms[model_ms.len() / 2],
            model_ms.last().unwrap(),
            model_ms.iter().filter(|&&ms| ms <= 500).count(),
            model_ms.len()
        );
    }
    println!("fast candidate max {}µs", samples.iter().max().unwrap());
}

pub(super) fn test_state(name: &str) -> State {
    let path = std::env::temp_dir().join(format!("lmsuggest-{name}-{}.sock", std::process::id()));
    let listener = UnixListener::bind(&path).unwrap();
    fs::remove_file(path).unwrap();
    State {
        active: None,
        trial: None,
        sessions: HashMap::new(),
        recent: VecDeque::new(),
        transfers: Default::default(),
        patterns: Patterns::default(),
        store: Store::open(Path::new(":memory:")).unwrap(),
        worker: None,
        preemptible: None,
        server: Default::default(),
        listener,
    }
}

fn permitted_message(state: &mut State, conn: &UnixStream, fields: &[&str]) {
    if let ["finish", sid, seq, ..] = fields {
        state.message(conn, &["begin", sid, seq, "eligible"]).unwrap();
    }
    state.message(conn, fields).unwrap();
}

#[test]
fn inference_does_not_follow_the_shell_into_an_unrelated_directory() {
    let mut state = test_state("scope");
    let (conn, _peer) = UnixStream::pair().unwrap();
    let (tx, rx) = mpsc::channel();
    state.worker = Some(tx);
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    state.message(&conn, &["capture", "s", "1", r#""ID\nremote-123""#]).unwrap();
    permitted_message(&mut state, &conn, &["finish", "s", "1", "/one", "0", "inventory list", "typed"]);
    for (cwd, local) in [("/two", false), ("/one", true)] {
        state.message(&conn, &["predict", "s", "2", cwd, "inspect pending"]).unwrap();
        let Work::Predict(job) = rx.try_recv().unwrap() else { panic!() };
        assert_eq!(job.prompt.contains("remote-123"), local);
        state.message(&conn, &["predict", "s", "3", cwd, "inventory li"]).unwrap();
        assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines, ["inventory list"]);
    }
}

#[test]
fn clear_discards_in_flight_executions_but_not_later_history() {
    let mut state = test_state("clear-running");
    let (conn, _peer) = UnixStream::pair().unwrap();
    for (sid, mode) in [("a", "eligible"), ("b", "history")] {
        state.message(&conn, &[crate::PROTOCOL, sid, "", "", ""]).unwrap();
        state.message(&conn, &["begin", sid, "1", mode]).unwrap();
    }
    state.message(&conn, &["clear"]).unwrap();
    for (sid, mode) in [("a", "eligible"), ("b", "history")] {
        state.message(&conn, &["capture", sid, "1", r#""old output""#]).unwrap();
        state.message(&conn, &["begin", sid, "2", mode]).unwrap();
        state.message(&conn, &["finish", sid, "1", "/", "0", "echo old", "typed"]).unwrap();
        state.message(&conn, &["finish", sid, "2", "/", "0", "echo new", "typed"]).unwrap();
        state.message(&conn, &["predict", sid, "3", "/", "echo "]).unwrap();
        assert_eq!(state.sessions[sid].request.as_ref().unwrap().lines, ["echo new"]);
    }
}

#[test]
fn delayed_capture_after_clear_preserves_new_output_on_either_side_of_begin() {
    for early in [false, true] {
        let mut state = test_state("clear-capture");
        let (conn, _peer) = UnixStream::pair().unwrap();
        let mut send = |fields: &[&str]| state.message(&conn, fields).unwrap();
        send(&[crate::PROTOCOL, "s", "", "", ""]);
        send(&["begin", "s", "1", "eligible"]);
        send(&["clear"]);
        send(&["finish", "s", "1", "/", "0", "docker ps", "typed"]);
        let begin = ["begin", "s", "2", "eligible"];
        if !early { send(&begin); }
        send(&["capture", "s", "2", r#""NAMES\nfresh""#]);
        send(&["capture", "s", "1", r#""NAMES\nstale""#]);
        if early { send(&begin); }
        send(&["finish", "s", "2", "/", "0", "docker ps", "typed"]);
        send(&["predict", "s", "3", "/", "docker logs "]);
        assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines, ["docker logs fresh"]);
    }
}

#[test]
fn git_add_uses_unstaged_status_paths() {
    let mut state = test_state("git-add");
    let (conn, _peer) = UnixStream::pair().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    let mut predict = |seq: &str, cmd: &str, output: &str, input: &str| {
        state.message(&conn, &["capture", "s", seq, &serde_json::to_string(output).unwrap()]).unwrap();
        permitted_message(&mut state, &conn, &["finish", "s", seq, "/", "0", cmd, "typed"]);
        state.message(&conn, &["predict", "s", seq, "/", input]).unwrap();
        state.sessions["s"].request.as_ref().unwrap().lines.clone()
    };
    let short = "## main\nM  staged\n \x1b[31mM\x1b[0m src/lib.rs\n?? aaa";
    assert_eq!(predict("1", "git st", short, "git add "),
        ["git add src/lib.rs", "git add .", "git add aaa"]);
    assert_eq!(predict("2", "git status -sb", short, "git add a"), ["git add aaa"]);
    let long = "Changes to be committed:\n\tmodified:   staged\nChanges not staged for commit:\n\tmodified:   file name\nUntracked files:\n  (use \"git add ...\")\n\tnew";
    assert_eq!(predict("3", "git status", long, "git add "),
        ["git add 'file name'", "git add .", "git add new"]);
    assert!(predict("4", "git st", "M  staged\n?? -f\n?? :/\n?? *.rs", "git add ").is_empty());
    assert_eq!(predict("5", "git st", "?? \"new file\"", "git add "),
        ["git add 'new file'", "git add ."]);
    assert_eq!(predict("6", "git status", "Untracked files:\n\tM notes", "git add "),
        ["git add 'M notes'", "git add ."]);
    assert_eq!(predict("7", "git status", r#"?? "my \346\226\207\".txt""#, "git add my\\ "),
        ["git add my\\ '文\".txt'"]);
    assert!(predict("8", "git status", r#"?? "my \044bad""#, "git add my\\ ").is_empty());
    assert!(predict("9", "git status", "?? {a,b}.txt", "git add {a,b}").is_empty());
    assert!(predict("10", "git status", r#"?? "se\143ret file""#, "git add se").is_empty());
    let ja = "コミット予定の変更 :\n\t変更 : staged\nコミット予定ではない変更 :\n\t変更 : \"\\346\\227\\245\\346\\234\\254 a\"\n未追跡ファイル:\n  (use git add)\n\tdraft:";
    assert_eq!(predict("11", "git status", ja, "git add "),
        ["git add '日本 a'", "git add .", "git add draft:"]);
    assert!(predict("12", "git status", "Unknown:\n\t変更 : staged", "git add ").is_empty());
    assert_eq!(predict("13", "git status", "未追跡ファイル:\n\t draft", "git add "),
        ["git add ' draft'", "git add ."]);
    assert!(predict("14", "git status --column", "未追跡ファイル:\n\tone  two", "git add ").is_empty());
}

#[test]
fn learned_output_survives_restart_but_not_forget_or_clear() {
    let path = std::env::temp_dir().join(format!("lmsuggest-output-{}.sqlite3", std::process::id()));
    let (conn, _peer) = UnixStream::pair().unwrap();
    let mut state = test_state("output");
    state.store = Store::open(&path).unwrap();
    let send = |state: &mut State, fields: &[&str]| permitted_message(state, &conn, fields);
    send(&mut state, &[crate::PROTOCOL, "s", "", "", ""]);
    for (seq, value, origin) in [
        ("1", "first", "typed"), ("3", "again", "accepted"), ("5", "edited", "edited"),
        ("7", "first", "typed"), ("9", "last", "typed"),
    ] {
        let output = format!(r#""ignored: something\noutput-only-label: {value}""#);
        send(&mut state, &["capture", "s", seq, &output]);
        send(&mut state, &["finish", "s", seq, "/", "0", "inspect", "typed"]);
        if seq == "9" {
            send(&mut state, &["predict", "s", "1", "/", "open l"]);
            assert!(state.sessions["s"].request.as_ref().unwrap().lines.is_empty());
        }
        send(&mut state, &["finish", "s", "next", "/", "0", &format!("open {value}"), origin]);
    }
    drop(state);
    let bytes = fs::read(&path).unwrap();
    assert!(!bytes.windows(b"output-only-label".len()).any(|w| w == b"output-only-label"));
    let mut state = test_state("reopen");
    state.store = Store::open(&path).unwrap();
    send(&mut state, &[crate::PROTOCOL, "t", "", "", ""]);
    send(&mut state, &["capture", "t", "1", r#""output-only-label: new name\nignored: no""#]);
    send(&mut state, &["finish", "t", "1", "/", "0", "inspect", "typed"]);
    send(&mut state, &["predict", "t", "2", "/", "open 'new "]);
    assert_eq!(state.sessions["t"].request.as_ref().unwrap().lines, ["open 'new name'"]);
    send(&mut state, &["capture", "t", "2", r#""ignored: other""#]);
    send(&mut state, &["finish", "t", "2", "/", "0", "inspect", "typed"]);
    send(&mut state, &["predict", "t", "3", "/", "open "]);
    assert!(state.sessions["t"].request.as_ref().unwrap().lines.is_empty());
    send(&mut state, &["forget-patterns", "/"]);
    send(&mut state, &["predict", "t", "4", "/", "open f"]);
    assert_eq!(state.sessions["t"].request.as_ref().unwrap().lines, ["open first"]);
    send(&mut state, &["finish", "t", "3", "/", "0", "open other", "typed"]);
    assert!(!state.store.output_patterns("/").unwrap().is_empty());
    send(&mut state, &["clear"]);
    assert!(state.store.output_patterns("/").unwrap().is_empty());
    drop(state);
    fs::remove_file(path).unwrap();
}

#[test]
fn sequences_bind_current_output_only_and_never_save_fixed_job_ids() {
    let mut state = test_state("sequence-output");
    let (conn, _peer) = UnixStream::pair().unwrap();
    let send = |state: &mut State, fields: &[&str]| permitted_message(state, &conn, fields);
    send(&mut state, &["learn", "patterns", "on"]);
    for sid in ["a", "b"] {
        send(&mut state, &[crate::PROTOCOL, sid, "", "", ""]);
        send(&mut state, &["work", sid, "structure"]);
    }
    for (seq, id) in [("1", "alpha"), ("4", "beta")] {
        send(&mut state, &["capture", "a", seq, &format!(r#""ID NAME\n{id} task""#)]);
        send(&mut state, &["finish", "a", seq, "/", "0", "jobs list", "typed"]);
        send(&mut state, &["finish", "a", "next", "/", "0", "inspect log", "typed"]);
        send(&mut state, &["finish", "a", "use", "/", "0", &format!("jobs logs {id}"), "typed"]);
    }
    assert!(state.store.templates("/").unwrap().iter().any(|(kind, _)| kind == "column"));
    for (seq, output, expected) in [("7", "NAME ID\\nnew gamma", vec!["jobs logs gamma"]), ("9", "NAME\\nmissing", vec![])] {
        send(&mut state, &["capture", "a", seq, &format!("\"{output}\"")]);
        send(&mut state, &["finish", "a", seq, "/", "0", "jobs list", "typed"]);
        send(&mut state, &["capture", "b", seq, r#""ID NAME\nstale other""#]);
        send(&mut state, &["finish", "b", seq, "/", "0", "jobs list", "typed"]);
        send(&mut state, &["finish", "a", "check", "/", "0", "inspect log", "typed"]);
        send(&mut state, &["predict", "a", seq, "/", "jobs logs "]);
        assert_eq!(state.sessions["a"].request.as_ref().unwrap().lines, expected);
    }
    for name in ["one", "two"] {
        send(&mut state, &["finish", "a", "start", "/", "0", &format!("build {name}"), "typed"]);
        send(&mut state, &["finish", "a", "list", "/", "0", "inventory list", "typed"]);
        send(&mut state, &["finish", "a", "end", "/", "0", &format!("deploy --job alpha {name}"), "typed"]);
    }
    // The listing predates the binding. Neither the full route nor its shorter
    // build → inspect suffix may treat an alphabetic job ID as a fixed verb.
    for (seq, name) in [("11", "one"), ("15", "two")] {
        send(&mut state, &["capture", "a", seq, r#""ID\nalpha""#]);
        send(&mut state, &["finish", "a", seq, "/", "0", "inventory list", "typed"]);
        send(&mut state, &["finish", "a", "build", "/", "0", &format!("build {name}"), "typed"]);
        send(&mut state, &["finish", "a", "inspect", "/", "0", "inspect log", "typed"]);
        send(&mut state, &["finish", "a", "deploy", "/", "0", &format!("deploy alpha {name}"), "typed"]);
    }
    send(&mut state, &["finish", "a", "build", "/", "0", "build three", "typed"]);
    send(&mut state, &["finish", "a", "inspect", "/", "0", "inspect log", "typed"]);
    send(&mut state, &["predict", "a", "19", "/", "deploy alpha th"]);
    assert!(state.sessions["a"].request.as_ref().unwrap().lines.is_empty());
    assert!(!state.store.templates("/").unwrap().iter().any(|(_, template)| template.contains("alpha")));
}

#[test]
fn git_add_learns_which_rows_and_when_to_stage_all() {
    let mut state = test_state("git-preference");
    let (conn, _peer) = UnixStream::pair().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    let mut step = |seq: &str, output: &str, selection: &str| {
        state.message(&conn, &["capture", "s", seq, &serde_json::to_string(output).unwrap()]).unwrap();
        permitted_message(&mut state, &conn, &["finish", "s", seq, "/", "0", "git st", "typed"]);
        state.message(&conn, &["predict", "s", seq, "/", "git add "]).unwrap();
        let request = state.sessions["s"].request.as_ref().unwrap();
        let top = (!request.tied).then(|| request.lines[0].clone());
        if !selection.is_empty() {
            permitted_message(&mut state, &conn, &["finish", "s", "next", "/", "0", selection, "typed"]);
        }
        top
    };
    assert_eq!(step("1", " M tracked\n?? aaa", "git add aaa").unwrap(), "git add tracked");
    assert_eq!(step("2", " M tracked\n?? bbb", "git add bbb").unwrap(), "git add tracked");
    assert_eq!(step("3", " M tracked\n?? ccc", "git add .").unwrap(), "git add ccc");
    step("4", " M tracked\n?? ddd", "git add .");
    step("5", " M tracked\n?? eee", "git add .");
    assert_eq!(step("6", " M tracked\n?? fff", "").unwrap(), "git add .");
    assert_eq!(step("7", " M one", "").unwrap(), "git add one");
}

#[test]
fn tie_cancels_pending_completion() {
    let mut state = test_state("tie");
    let (worker, jobs) = mpsc::channel();
    state.worker = Some(worker);
    let (conn, _peer) = UnixStream::pair().unwrap();
    for fields in [
        &[crate::PROTOCOL, "s", "", "", ""][..],
        &["capture", "s", "1", r#""NAMES\napi\nworker""#],
        &["finish", "s", "1", "/", "0", "docker ps", "typed"],
        &["predict", "s", "1", "/", "docker x"],
    ] {
        permitted_message(&mut state, &conn, fields);
    }
    let Work::Predict(pending) = jobs.try_recv().unwrap() else {
        panic!("expected pending completion");
    };
    state
        .message(&conn, &["predict", "s", "2", "/", "docker logs "])
        .unwrap();
    assert!(pending.cancel.load(Ordering::Acquire));
    state.message(&conn, &["more", "s", "2"]).unwrap();
    assert!(jobs.try_recv().is_err(), "tie started another inference");
}

#[test]
fn inference_requires_a_miss_or_explicit_request_and_respects_cancellation() {
    let mut state = test_state("fallback");
    let (worker, jobs) = mpsc::channel();
    state.worker = Some(worker);
    let (conn, _peer) = UnixStream::pair().unwrap();
    let mut send = |fields: &[&str]| permitted_message(&mut state, &conn, fields);
    send(&[crate::PROTOCOL, "s", "", "", ""]);
    send(&["finish", "s", "1", "/", "0", "echo hello", "typed"]);
    send(&["predict", "s", "1", "/", "echo h"]);
    send(&["more", "s", "0"]);
    assert!(jobs.try_recv().is_err());
    send(&["more", "s", "1"]);
    let Work::Predict(extra) = jobs.try_recv().unwrap() else { panic!() };
    send(&["predict", "s", "2", "/", "pkg info "]);
    assert!(extra.cancel.load(Ordering::Acquire));
    let Work::Predict(miss) = jobs.try_recv().unwrap() else { panic!() };
    send(&["pause", "s"]);
    assert!(miss.cancel.load(Ordering::Acquire));
    send(&["finish", "s", "2", "/", "0", "git push --force origin main", "typed"]);
    send(&["predict", "s", "3", "/", "git push "]);
    send(&["more", "s", "3"]);
    assert!(jobs.try_recv().is_err());
}

#[test]
fn learned_column_uses_only_current_rows_and_manual_project_evidence() {
    let mut state = test_state("columns");
    let (conn, peer) = UnixStream::pair().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut results = BufReader::new(peer).lines();
    let mut send = |fields: &[&str]| permitted_message(&mut state, &conn, fields);
    send(&[crate::PROTOCOL, "a", "", "", ""]);
    send(&[crate::PROTOCOL, "b", "", "", ""]);
    for (sid, seq, value, origin) in [
        ("a", "1", "841", "typed"),
        ("b", "1", "842", "typed"),
        ("a", "3", "843", "accepted"),
        ("a", "5", "844", "typed"),
    ] {
        let output = format!(r#""ID NAME\n{value} api""#);
        send(&["capture", sid, seq, &output]);
        let cwd = if sid == "b" { "/other" } else { "/" };
        send(&["finish", sid, seq, cwd, "0", "mycli list", "typed"]);
        if seq == "5" {
            send(&["gap", sid]);
        }
        let next = (seq.parse::<u32>().unwrap() + 1).to_string();
        send(&["finish", sid, &next, cwd, "0", &format!("mycli logs {value}"), origin]);
    }
    send(&["capture", "a", "7", r#""ID NAME\n850 before""#]);
    send(&["finish", "a", "7", "/", "0", "mycli list", "typed"]);
    send(&["predict", "a", "1", "/", "mycli logs "]);
    let before = results.next().unwrap().unwrap();
    assert!(before.contains("mycli logs before") && !before.contains("learned column"), "{before}");

    // The second eligible table arrives after both commands have finished.
    send(&["finish", "a", "8", "/", "0", "mycli list", "typed"]);
    send(&["finish", "a", "9", "/", "0", "mycli logs 852", "typed"]);
    send(&["capture", "a", "8", r#""NAME\tID\nqueue\t852""#]);
    send(&["finish", "a", "10", "/", "0", "mycli list", "typed"]);
    send(&["predict", "a", "2", "/", "mycli logs "]);
    send(&["capture", "a", "10", r#""ID NAME\n927 worker\n611 db\ndelete bad\n--force unsafe""#]);
    let tie = results.next().unwrap().unwrap();
    assert!(tie.starts_with("tie\t2\t") && tie.contains("mycli logs 927") && tie.contains("mycli logs 611"), "{tie}");
    assert!(!tie.contains("delete") && !tie.contains("--force") && !tie.contains("worker"));
    send(&["predict", "a", "3", "/", "mycli logs 6"]);
    let unique = results.next().unwrap().unwrap();
    assert!(unique.starts_with("result\t3\t") && unique.contains("mycli logs 611"), "{unique}");
    send(&["gap", "a"]);
    send(&["predict", "a", "4", "/", "mycli logs "]);
    send(&["capture", "a", "11", r#""NAME\nmissing""#]);
    send(&["finish", "a", "11", "/", "0", "mycli list", "typed"]);
    send(&["predict", "a", "5", "/", "mycli logs "]);
    send(&["why", "a"]);
    assert_eq!(results.next().unwrap().unwrap(), "No eligible candidates.");
    send(&["pause", "a"]);
    send(&["capture", "a", "12", r#""ID NAME\n980 after""#]);
    send(&["finish", "a", "12", "/", "0", "mycli list", "typed"]);
    send(&["predict", "a", "6", "/", "mycli logs "]);
    assert!(results.next().unwrap().unwrap().contains("mycli logs 980"));
}

#[test]
fn replayed_transfers_need_two_manual_successes() {
    let mut state = test_state("transfer-origin");
    let (conn, _peer) = UnixStream::pair().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    for (index, (origin, status)) in [("typed", "0"), ("accepted", "0"), ("edited", "0"),
        ("typed", "1"), ("typed", "0")].into_iter().enumerate() {
        let name = format!("case {index}");
        for (cmd, rc, kind) in [("edit", "0", "typed"), ("run", status, origin)] {
            permitted_message(&mut state, &conn, &["finish", "s", "1", "/", rc, &format!("{cmd} '{name}'"), kind]);
        }
        permitted_message(&mut state, &conn, &["finish", "s", "2", "/", "0", "edit 'new file'", "typed"]);
        state.message(&conn, &["predict", "s", "3", "/", "run 'new "]).unwrap();
        let lines = &state.sessions["s"].request.as_ref().unwrap().lines;
        if index < 4 { assert!(lines.is_empty(), "{lines:?}"); }
        else { assert_eq!(lines, &["run 'new file'"]); }
    }
}

#[test]
fn assisted_commands_and_existing_hits_dont_teach_patterns() {
    let mut state = test_state("validation");
    let (conn, _peer) = UnixStream::pair().unwrap();
    let mut send = |fields: &[&str]| permitted_message(&mut state, &conn, fields);
    send(&[crate::PROTOCOL, "s", "", "", ""]);
    for _ in 0..2 {
        send(&["finish", "s", "1", "/", "0", "true start", "typed"]);
        send(&["finish", "s", "2", "/", "0", "echo assisted", "accepted", "echo assisted"]);
        send(&["finish", "s", "3", "/", "0", "git log --oneline", "edited", "git log", "git log --oneline"]);
    }
    send(&["finish", "s", "4", "/", "0", "git switch feature/login", "typed"]);
    send(&["finish", "s", "5", "/", "0", "cargo test login", "typed"]);
    send(&["capture", "s", "6", r#""NAME\npayment""#]);
    send(&["finish", "s", "6", "/", "0", "cargo list", "typed"]);
    send(&["finish", "s", "7", "/", "0", "git switch feature/payment", "typed"]);
    send(&["finish", "s", "8", "/", "0", "cargo test payment", "typed"]);
    send(&["capture", "s", "9", r#""NAME\napi\nweb\ndb""#]);
    send(&["finish", "s", "9", "/", "0", "cargo list", "typed"]);
    send(&["finish", "s", "10", "/", "0", "git switch feature/users", "typed"]);
    send(&["finish", "s", "11", "/", "0", "cargo test users", "typed"]);
    let mut choices = vec![];
    state.store.rank(&mut choices, "echo ", "/", Some("true start"), now()).unwrap();
    assert!(choices.is_empty());
    state.patterns.suggest("/", None, "git l", now(), &mut choices);
    state.patterns.suggest("/", Some("git switch feature/search"), "cargo test ", now(), &mut choices);
    assert!(choices.is_empty(), "{choices:?}");
}

#[test]
fn refreshed_ties_and_appended_replies_match_explanations() {
    let mut state = test_state("refresh");
    let (conn, peer) = UnixStream::pair().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut results = BufReader::new(peer).lines().map(|line| line.unwrap());
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    permitted_message(&mut state, &conn, &["finish", "s", "1", "/", "0", "docker logs old", "typed"]);
    permitted_message(&mut state, &conn, &["finish", "s", "2", "/", "0", "docker ps", "typed"]);
    state.message(&conn, &["predict", "s", "1", "/", "docker logs "]).unwrap();
    assert!(results.next().unwrap().contains("docker logs old"));
    let session = state.sessions.get_mut("s").unwrap();
    session.append_model("docker logs other".into()).unwrap();
    assert!(results.next().unwrap().starts_with("append\t1\t"));
    assert_eq!(session.explanation.as_ref().unwrap().ranks[1].source, Source::Model);
    state.message(&conn, &["capture", "s", "2", r#""NAMES\nold""#]).unwrap();
    let refresh = results.next().unwrap();
    assert!(refresh.contains("container") && refresh.contains("docker logs other"), "{refresh}");
    state.message(&conn, &["select", "s", "1", "3", "docker logs other"]).unwrap();
    // Two history results and a new container would otherwise evict the model reply.
    state.message(&conn, &[crate::PROTOCOL, "other", "", "", ""]).unwrap();
    permitted_message(&mut state, &conn, &["finish", "other", "1", "/", "0", "docker logs backup", "typed"]);
    state.message(&conn, &["capture", "s", "2", r#""NAMES\nnew""#]).unwrap();
    let full = results.next().unwrap();
    assert_eq!(full.split('\t').nth(3), Some("1"));
    assert!(full.contains("docker logs new") && full.contains("docker logs other"), "{full}");
    assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines.len(), 3);
    state.message(&conn, &["capture", "s", "2", r#""NAMES\napi\nworker""#]).unwrap();
    let result = results.next().unwrap();
    assert!(result.starts_with("tie\t1\t") && result.contains("docker logs api"));
    assert!(state.sessions["s"].explanation.as_ref().unwrap().tied);
    state.message(&conn, &["predict", "s", "2", "/", "l"]).unwrap();
    assert!(!state.sessions["s"].explanation.as_ref().unwrap().tied);
}

fn history_and_model(state: &mut State, conn: &UnixStream) {
    state.message(conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    for (seq, command) in [("1", "docker logs old"), ("2", "docker logs old"),
                           ("3", "docker logs backup"), ("4", "docker ps")] {
        permitted_message(state, conn, &["finish", "s", seq, "/", "0", command, "typed"]);
    }
    state.message(conn, &["predict", "s", "1", "/", "docker logs "]).unwrap();
    state.sessions.get_mut("s").unwrap().append_model("docker logs other".into()).unwrap();
    assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines,
               ["docker logs old", "docker logs backup", "docker logs other"]);
}

#[test]
fn explicit_inference_survives_crossed_refresh_and_selection() {
    let mut state = test_state("pending-more");
    let (conn, _peer) = UnixStream::pair().unwrap();
    let (worker, jobs) = mpsc::channel();
    state.worker = Some(worker);
    let mut send = |fields: &[&str]| permitted_message(&mut state, &conn, fields);
    send(&[crate::PROTOCOL, "s", "", "", ""]);
    send(&["finish", "s", "1", "/", "0", "docker logs old", "typed"]);
    send(&["finish", "s", "2", "/", "0", "docker ps", "typed"]);
    send(&["predict", "s", "1", "/", "docker logs "]);
    send(&["capture", "s", "2", r#""NAMES\nnew""#]);
    send(&["more", "s", "1"]);
    let Work::Predict(first) = jobs.try_recv().unwrap() else { panic!() };
    send(&["select", "s", "1", "1", "docker logs old"]);
    assert!(!first.cancel.load(Ordering::Acquire));
    assert!(jobs.try_recv().is_err());
    send(&["capture", "s", "2", r#""NAMES\nfresh""#]);
    assert!(first.cancel.load(Ordering::Acquire));
    let Work::Predict(updated) = jobs.try_recv().unwrap() else { panic!() };
    assert!(updated.prompt.contains("fresh"));
    send(&["capture", "s", "2", r#""NAMES\napi\nworker""#]);
    assert!(updated.cancel.load(Ordering::Acquire));
    assert!(jobs.try_recv().is_err());
}

#[test]
fn late_selection_reconciles_overflow_but_not_a_suppressed_model() {
    let mut state = test_state("late-selection");
    let (conn, _peer) = UnixStream::pair().unwrap();
    history_and_model(&mut state, &conn);
    state.message(&conn, &["capture", "s", "4", r#""NAMES\nnew""#]).unwrap();
    let select = ["select", "s", "1", "2", "docker logs other"];
    state.message(&conn, &select).unwrap();
    assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines,
               ["docker logs new", "docker logs old", "docker logs other"]);
    state.message(&conn, &["capture", "s", "4", r#""NAMES\napi\nworker""#]).unwrap();
    state.message(&conn, &select).unwrap();
    let r = state.sessions["s"].request.as_ref().unwrap();
    assert!(r.tied && !r.lines.iter().any(|line| line == "docker logs other"));
}

#[test]
fn selected_history_beats_unselected_model_on_refresh() {
    let mut state = test_state("selected-history");
    let (conn, _peer) = UnixStream::pair().unwrap();
    history_and_model(&mut state, &conn);
    state.message(&conn, &["select", "s", "1", "2", "docker logs backup"]).unwrap();
    state.message(&conn, &["capture", "s", "4", r#""NAMES\nnew""#]).unwrap();
    let request = state.sessions["s"].request.as_ref().unwrap();
    assert_eq!(request.lines, ["docker logs new", "docker logs old", "docker logs backup"]);
}

#[test]
fn changed_working_context_discards_prepared_selection() {
    let mut state = test_state("stale-selection");
    let (conn, _peer) = UnixStream::pair().unwrap();
    history_and_model(&mut state, &conn);
    let session = state.sessions.get_mut("s").unwrap();
    session.select_next = true;
    session.prepared = Some(("a previous prompt".into(), "2".into()));
    session.request.as_mut().unwrap().revision = 0;
    state.predict("s", false).unwrap();
    assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines[0], "docker logs old");
}

#[test]
fn speculative_work_yields_to_interactive_requests_in_another_shell() {
    let mut state = test_state("idle");
    let (conn, _peer) = UnixStream::pair().unwrap();
    let (worker, jobs) = mpsc::channel();
    state.worker = Some(worker);
    for sid in ["a", "b"] {
        state.message(&conn, &[crate::PROTOCOL, sid, "", "", ""]).unwrap();
    }
    permitted_message(&mut state, &conn, &["finish", "a", "1", "/", "0", "echo hello", "typed", "", "", "", "1"]);
    state.message(&conn, &["track", "a", "control"]).unwrap();
    state.message(&conn, &["predict", "a", "1", "/", ""]).unwrap();
    let Work::Predict(idle) = jobs.try_recv().unwrap() else { panic!() };
    state.message(&conn, &["capture", "a", "1", r#""hello""#]).unwrap();
    assert!(idle.cancel.load(Ordering::Acquire));
    let Work::Predict(refreshed) = jobs.try_recv().unwrap() else { panic!() };
    state.message(&conn, &["predict", "b", "2", "/", "unknowncmd "]).unwrap();
    assert!(refreshed.cancel.load(Ordering::Acquire));
    assert_eq!(state.sessions["a"].idle.cancelled, 1);
    assert!(matches!(jobs.try_recv(), Ok(Work::Predict(_))));
}

#[test]
fn live_single_field_expires_even_without_an_intervening_command() {
    let mut state = test_state("expired-field");
    let (conn, _peer) = UnixStream::pair().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    permitted_message(&mut state, &conn, &["finish", "s", "1", "/", "0", "orbit publish", "typed"]);
    state.message(&conn, &["capture", "s", "1", r#""{\"revision\":\"nebula-31\"}""#]).unwrap();
    state.message(&conn, &["predict", "s", "1", "/", "orbit verify "]).unwrap();
    assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines, ["orbit verify nebula-31"]);
    state.recent[0].stamp = now() - 301;
    state.message(&conn, &["predict", "s", "2", "/", "orbit verify "]).unwrap();
    assert!(state.sessions["s"].request.as_ref().unwrap().lines.is_empty());
}

#[test]
fn ssh_reuses_only_connection_parameters() {
    for (source, status, input, expected) in [
        ("ssh -p 2222 user@host", 255, "ssh-copy-id ", "ssh-copy-id -p 2222 user@host"),
        ("ssh -l alice -p2222 host uptime", 0, "ssh-copy-id -p 22", "ssh-copy-id -p 2222 alice@host"),
        ("ssh-copy-id -i key -p 2200 bob@box", 0, "ssh ", "ssh -p 2200 bob@box"),
        ("ssh -o Port=22 -o User=dev host", 0, "ssh-copy-id ", "ssh-copy-id -p 22 dev@host"),
        ("ssh -p 22 user@host", 0, "ssh-copy-id -p 23 ", ""),
        ("ssh -l other user@host", 0, "ssh-copy-id ", ""),
        ("ssh -p 65536 host", 255, "ssh-copy-id ", ""),
        ("ssh -Z file host", 255, "ssh-copy-id ", ""),
        ("ssh host -p 2222 -l alice", 0, "ssh-copy-id ", "ssh-copy-id -p 2222 alice@host"),
        ("ssh -l alice host", 0, "ssh -l alice ", "ssh -l alice host"),
        ("ssh alice@host uptime -p 23", 0, "ssh -l bob ", ""),
        ("ssh alice@host uptime -p 23", 0, "ssh-copy-id ", "ssh-copy-id alice@host"),
        ("ssh -p 22 alice@host", 0, "ssh -p22 -l alice ", "ssh -p22 -l alice host"),
        ("ssh host uptime", 0, "ssh host ", ""),
        ("ssh user@host", 255, "", ""),
    ] {
        let mut state = test_state("ssh-options");
        let (conn, _peer) = UnixStream::pair().unwrap();
        state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
        permitted_message(&mut state, &conn, &["finish", "s", "1", "/", &status.to_string(), source, "typed"]);
        state.message(&conn, &["predict", "s", "2", "/", input]).unwrap();
        let lines = &state.sessions["s"].request.as_ref().unwrap().lines;
        assert_eq!(lines.first().map_or("", String::as_str), expected, "{source}");
    }
}

#[test]
fn git_verbs_fill_only_unambiguous_subcommand_misses() {
    let mut state = test_state("git-verbs");
    let (conn, _peer) = UnixStream::pair().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    permitted_message(&mut state, &conn, &["finish", "s", "1", "/", "0", "git log --oneline", "typed"]);
    let mut predict = |input| {
        state.message(&conn, &["predict", "s", "2", "/", input]).unwrap();
        state.sessions["s"].request.as_ref().unwrap().lines.clone()
    };
    assert_eq!(predict("git sho"), ["git show"]);
    assert_eq!(predict("git lo"), ["git log --oneline"]);
    assert_eq!(predict("git "), ["git log --oneline"]);
    for input in ["git s", "git ls-", "git pu", "git reset ", "git add sta", "git log sta", "git status"] {
        assert!(predict(input).is_empty(), "{input}");
    }
    assert_eq!(predict("git di"), ["git diff"]);
    state.message(&conn, &["feedback", "s", "2", "reject", "git diff"]).unwrap();
    state.message(&conn, &["predict", "s", "3", "/", "git di"]).unwrap();
    assert!(state.sessions["s"].request.as_ref().unwrap().lines.is_empty());
}

#[test]
fn completed_lookahead_survives_only_compatible_edits() {
    let mut state = test_state("cache");
    let (conn, _peer) = UnixStream::pair().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    state.message(&conn, &["predict", "s", "1", "/", ""]).unwrap();
    state.sessions.get_mut("s").unwrap().append_model("git status".into()).unwrap();
    let (worker, jobs) = mpsc::channel();
    state.worker = Some(worker);
    state.message(&conn, &["predict", "s", "2", "/", "git s"]).unwrap();
    assert!(jobs.try_recv().is_err());
    assert_eq!(state.sessions["s"].request.as_ref().unwrap().lines, ["git status"]);
    assert_eq!(state.sessions["s"].explanation.as_ref().unwrap().ranks[0].source, Source::Model);
    state.message(&conn, &["predict", "s", "3", "/", "git l"]).unwrap();
    assert!(matches!(jobs.try_recv(), Ok(Work::Predict(_))));
}

#[test]
fn live_inputs_distinguish_paths_from_patterns_options_and_outputs() {
    let dir = std::env::temp_dir().join(format!("lmsuggest-inputs-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let cwd = dir.to_str().unwrap();
    for name in ["one", "two words", "-file"] { fs::write(dir.join(name), "").unwrap(); }
    fs::create_dir(dir.join("src")).unwrap();
    std::os::unix::fs::symlink("missing", dir.join("broken")).unwrap();
    for cmd in ["head -qn 5", "tail --lines=3", "less -N", "more", "bat -l json", "wc -l",
                "sort -o new", "cut -d : -f 2", "sed -n '1p'", "awk -F : '1'", "jq '.name'",
                "grep -in 'not a file'", "rg -g '*.rs' -e word", "stat -c %n", "file", "ls -la",
                "du -d 1", "diff one", "sha256sum", "command /usr/bin/head", "sudo tail -n10",
                "env -u LANG cat", "env -iu LANG X=1 cat", "sudo -nu root -- cat",
                "time -f fmt cat", "command -p env --unset=LANG sudo --user root /bin/less"] {
        assert!(available_inputs(&format!("{cmd} 'two words'"), cwd), "{cmd}");
        assert!(!available_inputs(&format!("{cmd} missing"), cwd), "{cmd}");
    }
    for line in ["head -- -file", "tail -n +2 -", "less +G one", "head *.txt", "wc ~/notes",
                 "head /dev/null", "grep -e needle", "grep -f one src", "rg --files src",
                 "ls broken", "rm broken", "cd src", "cd -", "cd old new", "find src -name missing",
                 "cp one new", "mv src new", "cp -R src new", "cp one 'two words' src",
                 "mv -t src one", "cp --target-directory=src one", "uniq one new", "tar -cf new one",
                 "cp -t src one 'two words'", "mv -tsrc one 'two words'", "cp --parents one src",
                 "env -C src cat missing", "sudo -D src cat missing", "sudo -Dsrc cat missing",
                 "command -v cat missing", "env -C/user cat missing",
                 "jq --slurpfile cfg one '.name' 'two words'", "jq --rawfile cfg 'two words' '.name' one",
                 "jq --arg label missing --argjson count 2 '.name' one",
                 "touch new", "mkdir new", "vim new", "echo missing", "git switch missing"] {
        assert!(available_inputs(line, cwd), "{line}");
    }
    for line in ["head one missing", "tail -- -missing", "less src", "more broken", "cd one",
                 "cd missing", "rm missing", "find missing -name one", "grep -f missing one",
                 "grep --regexp=needle missing", "rg --files missing", "sed -e p missing",
                 "mv missing new", "cp one missing src", "cp one 'two words' new", "cp -t one src",
                 "cp -t src missing", "mv missing -t src", "uniq missing new", "tar -tf missing",
                 "cp -t src one missing", "mv --target-directory=src one missing",
                 "jq --slurpfile cfg missing '.name' one", "jq --rawfile cfg one '.name' missing",
                 "cp --parents one new", "unzip -l missing"] {
        assert!(!available_inputs(line, cwd), "{line}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_input_does_not_block_a_fresh_prediction() {
    let mut state = test_state("input-lookahead");
    let (conn, _peer) = UnixStream::pair().unwrap();
    let dir = std::env::temp_dir().join(format!("lmsuggest-cat-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let cwd = dir.to_str().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    state.message(&conn, &["predict", "s", "1", cwd, ""]).unwrap();
    state.sessions.get_mut("s").unwrap().lookahead = Some(("head -n 5 stale".into(), Source::Lookahead));
    let (worker, jobs) = mpsc::channel();
    state.worker = Some(worker);
    state.message(&conn, &["predict", "s", "2", cwd, "head "]).unwrap();
    assert!(matches!(jobs.try_recv(), Ok(Work::Predict(_))));
    let session = state.sessions.get_mut("s").unwrap();
    session.append_model("head -n 5 stale".into()).unwrap();
    session.append_model("head -n 5 /dev/null".into()).unwrap();
    assert_eq!(session.request.as_ref().unwrap().lines, ["head -n 5 /dev/null"]);
    state.message(&conn, &["predict", "s", "3", cwd, "cat "]).unwrap();
    let session = state.sessions.get_mut("s").unwrap();
    session.append_model("cat stale".into()).unwrap();
    session.append_model("cat .".into()).unwrap();
    session.append_model("cat -n -- -missing".into()).unwrap();
    session.append_model("cat -".into()).unwrap();
    session.append_model("cat *.txt".into()).unwrap();
    session.append_model("cat /dev/null".into()).unwrap();
    assert_eq!(session.request.as_ref().unwrap().lines, ["cat -", "cat *.txt", "cat /dev/null"]);
    fs::remove_dir(dir).unwrap();
}

#[test]
fn truncated_tables_cannot_establish_a_unique_match() {
    let mut state = test_state("incomplete");
    let (conn, _peer) = UnixStream::pair().unwrap();
    state.message(&conn, &[crate::PROTOCOL, "s", "", "", ""]).unwrap();
    for (seq, value) in [("1", "841"), ("3", "852")] {
        let data = format!("ID NAME\n{value} a\n{}{value} b", "0 other\n".repeat(94));
        state.message(&conn, &["capture", "s", seq, &serde_json::to_string(&data).unwrap()]).unwrap();
        permitted_message(&mut state, &conn, &["finish", "s", seq, "/", "0", "tool list", "typed"]);
        permitted_message(&mut state, &conn, &["finish", "s", "next", "/", "0", &format!("tool logs {value}"), "typed"]);
    }
    let src = &state.recent[1].event;
    assert!(src.incomplete && predict::columns::candidates(&state.store, "/", src, "tool logs ", Some("/")).unwrap().is_none());
    let complete = format!("{}\n", "x".repeat(1023)).repeat(8);
    assert!(!clean_output(&complete).1);
    assert!(clean_output(&format!("{}あ", complete.trim_end())).1);
}

#[test]
fn guardrails() {
    for (prefix, line) in [
        ("", "rm example"),
        ("rm ", "rm -rf example"),
        ("", "chmod +x private"),
        ("echo ", "echo x; false"),
        ("cd ", "cd $(false)"),
        ("ssh ", "ssh other\nnext"),
    ] {
        assert!(!permitted(prefix, &llm(line.into())), "{line}");
    }
    for (input, line, allowed) in [
        ("git push ", "git push --force origin main", false),
        ("git push --fo", "git push --force origin main", false),
        ("git push origin ", "git push origin '--force' main", false),
        ("git push --force ", "git push --force --force main", false),
        (
            "git push ",
            "git push --force-with-lease=main origin",
            false,
        ),
        ("git push ", "git push origin +main", false),
        ("git clean ", "git clean -fd", false),
        ("git reset ", "git reset --hard HEAD", false),
        ("git push ", "git push origin main", true),
        ("git push --force ", "git push --force origin main", true),
    ] {
        let mut history = vec![Candidate::new(line.into(), "history".into(), 50.)];
        select(&mut history, input);
        assert_eq!(!history.is_empty(), allowed, "history: {input:?} -> {line}");
        assert_eq!(
            model_allowed(input, &llm(line.into())),
            allowed,
            "model: {input:?} -> {line}"
        );
    }
    assert!(sensitive(" echo private"));
    assert!(sensitive("curl -H 'Authorization: Bearer abc'"));
}
