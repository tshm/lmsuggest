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
    let mut model = model::Model::new();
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
            };
            db.record(&seed, cwd, previous, stamp, None).unwrap();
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
            let remaining = expected.len() - input.len();
            if hit {
                s[3] += remaining.saturating_sub(1);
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

#[test]
fn tie_cancels_pending_lookahead() {
    let path = std::env::temp_dir().join(format!("lmsuggest-tie-{}.sock", std::process::id()));
    let listener = UnixListener::bind(&path).unwrap();
    fs::remove_file(path).unwrap();
    let (worker, jobs) = mpsc::channel();
    let mut state = State {
        sessions: HashMap::new(),
        recent: VecDeque::new(),
        store: Store::open(Path::new(":memory:")).unwrap(),
        worker: Some(worker),
        listener,
    };
    let (conn, _peer) = UnixStream::pair().unwrap();
    for fields in [
        &["hello", "s", "", "", ""][..],
        &["capture", "s", "1", r#""NAMES\napi\nworker""#],
        &["finish", "s", "1", "/", "0", "docker ps"],
        &["predict", "s", "1", "/", ""],
    ] {
        state.message(&conn, fields).unwrap();
    }
    let Work::Predict(lookahead) = jobs.try_recv().unwrap() else {
        panic!("expected lookahead");
    };
    state
        .message(&conn, &["predict", "s", "2", "/", "docker logs "])
        .unwrap();
    assert!(lookahead.cancel.load(Ordering::Acquire));
    assert!(jobs.try_recv().is_err(), "tie started another inference");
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
        let mut history = vec![Candidate {
            line: line.into(),
            reason: "history".into(),
            score: 50.,
        }];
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
