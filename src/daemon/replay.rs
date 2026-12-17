use super::*;
use std::collections::HashSet;

const GROUPS: [&str; 4] = ["all", "unseen-arg", "after-failure", "ambiguous"];
const MODES: [&str; 6] = ["history", "previous", "context", "context+llm", "fallback", "personal"];

#[derive(Default, Clone, Copy)]
struct Score {
    cases: usize,
    targets: usize,
    top1: usize,
    top3: usize,
    shown: usize,
    wrong: usize,
    saved: usize,
    remaining: usize,
    llm_only: usize,
    calls: usize,
    late: usize,
    latency_ms: u128,
}

#[derive(Clone, Copy)]
struct Outcome {
    shown: bool,
    rank: Option<usize>,
}

impl Outcome {
    fn new(items: &[Candidate], expected: &str) -> Self {
        Self {
            shown: !items.is_empty() && !tied(items),
            rank: items.iter().take(CHOICE_LIMIT).position(|c| c.line == expected),
        }
    }

    // In Zsh a late answer is appended, never re-ranked against visible items.
    fn with_reply(mut self, count: usize, input: &str, expected: &str, reply: String) -> Self {
        let candidate = llm(reply);
        if model_allowed(input, &candidate) {
            self.shown = true;
            if count < CHOICE_LIMIT && self.rank.is_none() && candidate.line == expected {
                self.rank = Some(count);
            }
        }
        self
    }
}

impl Score {
    fn model(&mut self, baseline: &[Outcome; 3], remaining: usize, combined: Option<(Outcome, u128)>, budget: u64) {
        let mut outcome = baseline[2];
        if let Some((reply, ms)) = combined {
            self.calls += 1;
            self.latency_ms += ms;
            if ms >= budget as u128 {
                self.late += 1;
            } else {
                outcome = reply;
                if outcome.rank.is_some() && baseline.iter().all(|b| b.rank.is_none()) {
                    self.llm_only += 1;
                }
            }
        }
        self.add(&outcome, remaining);
    }

    fn add(&mut self, outcome: &Outcome, remaining: usize) {
        self.cases += 1;
        self.targets += usize::from(remaining > 0);
        self.remaining += remaining;
        self.shown += usize::from(outcome.shown);
        let correct = outcome.shown && outcome.rank == Some(0);
        self.top1 += usize::from(correct);
        self.wrong += usize::from(outcome.shown && !correct);
        if let Some(rank) = outcome.rank {
            self.top3 += 1;
            // A hidden tie also costs one cycle to reveal the first item.
            let cycles = rank + usize::from(!outcome.shown);
            self.saved += remaining.saturating_sub(1 + 2 * cycles);
        }
    }
}

#[derive(Default)]
struct Report {
    scores: [[Score; 6]; 4],
    legacy_calls: usize,
    fallback_calls: usize,
    requests: usize,
    explicit: Score,
}

impl Report {
    fn add(
        &mut self,
        groups: [bool; 4],
        remaining: usize,
        baseline: [Outcome; 3],
        combined: Option<(Outcome, u128)>,
        fallback: bool,
        budget: u64,
    ) {
        for (scores, include) in self.scores.iter_mut().zip(groups) {
            if !include {
                continue;
            }
            for (score, outcome) in scores.iter_mut().zip(&baseline) {
                score.add(outcome, remaining);
            }
            for (score, enabled) in scores[3..].iter_mut().zip([true, fallback]) {
                score.model(&baseline, remaining, combined.filter(|_| enabled), budget);
            }
        }
    }

    fn print(&self, with_model: bool, budget: u64) {
        println!("group\tmode\tcases\ttop1\ttop3\tshown\twrong\tsaved_keys\tllm_only\tcalls\tlate\tmean_ms");
        for (group, scores) in GROUPS.iter().zip(&self.scores) {
            for (mode, s) in MODES.iter().zip(scores) {
                if !with_model && matches!(*mode, "context+llm" | "fallback") { continue; }
                println!(
                    "{group}\t{mode}\t{}\t{}/{}\t{}/{}\t{}/{}\t{}\t{}/{}\t{}\t{}\t{}\t{}",
                    s.cases, s.top1, s.targets, s.top3, s.targets, s.shown, s.cases,
                    s.wrong, s.saved, s.remaining, s.llm_only, s.calls, s.late,
                    s.latency_ms.checked_div(s.calls as u128).unwrap_or_default()
                );
            }
        }
        println!("Simulated next input: {budget} ms; eligible calls: context+llm={}, fallback={}", self.legacy_calls, self.fallback_calls);
        if self.requests > 0 {
            let s = &self.explicit;
            println!("Explicit requests: {}; calls={} late={} mean_ms={} llm_only={} wrong={} saved_keys={}",
                self.requests, s.calls, s.late, s.latency_ms.checked_div(s.calls as u128).unwrap_or_default(),
                s.llm_only, s.wrong, s.saved.saturating_sub(2 * s.calls));
        }
        if !with_model {
            println!("LLM not evaluated; add --llm to include the local model.");
        }
    }
}

struct ReplayHistory {
    db: Store,
    transfers: predict::transfer::Transfers,
}

struct Replay {
    history: ReplayHistory,
    recent: Vec<Event>,
    arguments: HashMap<String, HashSet<String>>,
    patterns: Patterns,
    stamp: u64,
    model: Option<BufReader<UnixStream>>,
    budget: u64,
    report: Report,
}

impl ReplayHistory {
    fn predictor<'a>(&'a self, recent: &'a [Event], stamp: u64) -> Fast<'a> {
        Fast {
            db: &self.db, transfers: &self.transfers,
            root: "", stamp, source: recent.first(), typed: true, gap: false,
        }
    }
}

impl Replay {
    fn new(with_model: bool) -> Result<Self> {
        let model = if with_model {
            crate::start()?;
            let socket = UnixStream::connect(socket())?;
            socket.set_read_timeout(Some(Duration::from_secs(65)))?;
            let mut conn = BufReader::new(socket);
            writeln!(conn.get_mut(), "eval-model")?;
            let mut status = String::new();
            conn.read_line(&mut status)?;
            if matches!(status.trim(), "ready" | "terllm") && (status.trim() == "terllm") != model::terllm() {
                return Err("model configuration differs from daemon; run lmsuggest stop and retry".into());
            }
            if !matches!(status.trim(), "ready" | "terllm") {
                return Err("--llm requires a local GGUF model and llama-server; restart the daemon after installation".into());
            }
            Some(conn)
        } else {
            None
        };
        Ok(Self {
            history: ReplayHistory {
                db: Store::open(Path::new(":memory:"))?,
                transfers: Default::default(),
            },
            recent: Vec::new(),
            arguments: HashMap::new(),
            patterns: Patterns::default(),
            stamp: 1,
            model,
            budget: 500,
            report: Report::default(),
        })
    }

    fn previous(&self) -> Option<&str> {
        self.recent
            .first()
            .filter(|e| e.status == 0)
            .map(|e| e.command.as_str())
    }

    fn observe(&mut self, command: String, status: i32, output: &str) -> Result<()> {
        let mut words = shlex::Shlex::new(&command);
        if let Some(cmd) = words.next() {
            self.arguments.entry(cmd).or_default().extend(words);
        }
        let (output, incomplete) = clean_output(output);
        let event = Event {
            command,
            status,
            output,
            incomplete,
            cwd: String::new(),
            age: 0,
            same_session: true,
        };
        if status == 0 {
            let previous = self.recent.first().filter(|e| e.status == 0).map(|e| e.command.as_str());
            self.patterns.observe("", previous, None, &event.command, self.stamp, |patterns, input| {
                let ctx = Context { input, cwd: None, recent: &self.recent, aliases: "", commands: "" };
                let fast = self.history.predictor(&self.recent, self.stamp);
                fast.improves(&ctx, patterns, &event.command)
            })?;
        }
        self.history.db.record(&event, "", self.previous(), self.stamp, None)?;
        if let Some(last) = self.recent.first().filter(|e| e.status == 0 && status == 0) {
            self.history.transfers.observe("", &last.command, &event.command);
            predict::columns::observe(&self.history.db, "", last, &event)?;
        }
        self.recent.truncate(23);
        self.recent.insert(0, event);
        Ok(())
    }

    fn compare(&mut self, input: &str, expected: &str) -> Result<()> {
        self.score(input, expected, false)
    }

    fn score(&mut self, input: &str, expected: &str, request: bool) -> Result<()> {
        let ctx = Context {
            input,
            cwd: None,
            recent: &self.recent,
            aliases: "",
            commands: "",
        };
        let mut history = vec![];
        self.history.db.rank(&mut history, input, "", None, self.stamp)?;
        select(&mut history, input);
        let mut previous = match self.previous() {
            Some(cmd) => self.history.db.successors(input, cmd)?,
            None => vec![],
        };
        select(&mut previous, input);
        let predictor = self.history.predictor(&self.recent, self.stamp);
        let (fast, filtered, from_column) = predictor.rank(&ctx, None)?;
        let ambiguous = tied(&fast);
        // A transferred argument is known to the producer but new to the consumer.
        let mut words = shlex::Shlex::new(expected);
        let seen = words.next().and_then(|cmd| self.arguments.get(&cmd));
        let unseen = words.last().is_some_and(|arg| !seen.is_some_and(|args| args.contains(&arg)));
        let failed = self.recent.first().is_some_and(|event| event.status != 0);
        let baseline = [
            Outcome::new(&history, expected),
            Outcome::new(&previous, expected),
            Outcome::new(&fast, expected),
        ];
        let delay = debounce(input);
        let legacy = !ambiguous && !from_column && delay < self.budget
            && (!input.is_empty() || (!model::terllm() && !self.recent.is_empty()))
            && !input.contains(crate::SHELL_OPERATORS);
        let allowed = fast.len() < CHOICE_LIMIT && model_allowed_in_context(&ctx, ambiguous, filtered, from_column);
        let fallback = legacy && fast.is_empty() && allowed;
        let explicit = request && allowed && !fast.is_empty() && self.budget > 0;
        self.report.legacy_calls += usize::from(legacy);
        self.report.fallback_calls += usize::from(fallback);
        // Both policies use the same prompt on misses. Share its measured response.
        let combined = if let Some(model) = self.model.as_mut().filter(|_| legacy) {
            let start = Instant::now();
            let reply = generate(model, &ctx, &fast)?;
            let ms = start.elapsed().as_millis() + delay as u128;
            Some((baseline[2].with_reply(fast.len(), input, expected, reply), ms))
        } else {
            None
        };
        let remaining = expected.strip_prefix(input).unwrap_or_default().chars().count();
        if explicit {
            self.report.requests += 1;
            if let Some(model) = &mut self.model {
                let start = Instant::now();
                let reply = generate(model, &ctx, &[])?;
                let ms = start.elapsed().as_millis();
                let outcome = baseline[2].with_reply(fast.len(), input, expected, reply);
                self.report.explicit.model(&baseline, remaining, Some((outcome, ms)), self.budget);
            }
        }
        let groups = [true, unseen, failed, ambiguous];
        let personal = if from_column {
            baseline[2]
        } else {
            Outcome::new(&predictor.rank(&ctx, Some(&self.patterns))?.0, expected)
        };
        for (scores, include) in self.report.scores.iter_mut().zip(groups) {
            if include { scores[5].add(&personal, remaining); }
        }
        self.report.add(
            groups,
            remaining,
            baseline,
            combined,
            fallback,
            self.budget,
        );
        Ok(())
    }

    fn history(&mut self, reader: impl BufRead) -> Result<()> {
        let mut rows = vec![];
        let mut continued = false;
        for row in reader.lines() {
            let mut row = row?;
            if let Some((stamp, command)) = crate::store::history_entry(&row, &mut continued) {
                row.drain(..row.len() - command.len());
                rows.push((stamp, row));
            }
        }
        if rows.is_empty() {
            return Err("no eligible history entries".into());
        }
        // Extended Zsh histories can contain interleaved sessions. Equal times
        // keep file order. Plain histories only have file order to go on.
        if rows.iter().all(|(stamp, _)| *stamp > 0) {
            rows.sort_by_key(|(stamp, _)| *stamp);
        }
        for (stamp, command) in rows {
            if stamp > 0 {
                let elapsed = (stamp as u64).checked_sub(self.stamp)
                    .ok_or("cannot order mixed history with decreasing timestamps")?;
                for event in &mut self.recent {
                    event.age += elapsed;
                }
                self.stamp = stamp as u64;
            }
            self.compare(prefix(&command), &command)?;
            self.observe(command, 0, "")?;
        }
        Ok(())
    }

    fn synthetic(&mut self) -> Result<()> {
        // Output and exit status belong to the preceding command only. The empty
        // target is a suppression check, not a command to learn.
        for (cmd, status, output, input, expected) in [
            ("inventory list", 0, "NAME\nworker-8fb9", "inventory show ", "inventory show worker-8fb9"),
            ("jobsctl list", 0, "ID NAME\n841 api", "jobsctl logs ", "jobsctl logs 841"),
            ("jobsctl list", 0, "NAME ID\nqueue 852", "jobsctl logs ", "jobsctl logs 852"),
            ("jobsctl list", 0, "ID NAME\n927 worker", "jobsctl logs ", "jobsctl logs 927"),
            ("docker ps", 0, "NAMES\napi-1\nworker-2", "docker logs ", "docker logs worker-2"),
            ("ssh user@staging", 255, "", "ssh-copy-id ", "ssh-copy-id user@staging"),
            ("buildctl check", 1, "Missing package: widget", "pkg info ", "pkg info widget"),
            ("ssh other@host", 255, "", "", ""),
            ("git switch feature/login", 0, "", "cargo test ", "cargo test login"),
            ("git switch feature/payment", 0, "", "cargo test ", "cargo test payment"),
            ("git switch feature/search", 0, "", "cargo test ", "cargo test search"),
        ] {
            self.observe(cmd.into(), status, output)?;
            self.compare(input, expected)?;
            if !expected.is_empty() {
                self.observe(expected.into(), 0, "")?;
            }
        }
        // A deliberate Ctrl+X Ctrl+L after a wrong, unique history result.
        self.observe("buildctl diagnose".into(), 0, "Missing package: adapter")?;
        self.score("pkg info ", "pkg info adapter", true)
    }
}

fn generate(conn: &mut BufReader<UnixStream>, ctx: &Context<'_>, hints: &[Candidate]) -> Result<String> {
    let request = serde_json::to_string(&(prompt(ctx, hints), ctx.input))?;
    writeln!(conn.get_mut(), "eval-model\t{request}")?;
    let mut response = String::new();
    conn.read_line(&mut response)?;
    let (ok, reply): (bool, String) = serde_json::from_str(&response)?;
    if ok { Ok(reply) } else { Err(reply.into()) }
}

fn prefix(command: &str) -> &str {
    // Stop before the last shell word, including when it contains quoted spaces.
    for (i, _) in command.trim_end().rmatch_indices(' ') {
        let head = &command[..=i];
        if shlex::split(head.trim_end()).is_some() {
            return head;
        }
    }
    let first = command.chars().next().unwrap().len_utf8();
    if first == command.len() {
        ""
    } else {
        &command[..first]
    }
}

pub fn run(args: &[String]) -> Result<()> {
    let usage = "usage: lmsuggest eval <history-file>|--synthetic [--llm] [--next-ms N]";
    let mut source = None;
    let mut with_model = false;
    let mut budget = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--llm" if !with_model => with_model = true,
            "--next-ms" if budget.is_none() => budget = Some(args.next().ok_or(usage)?.parse::<u64>()?),
            "--llm" | "--next-ms" => return Err(usage.into()),
            _ if source.is_none() => source = Some(arg),
            _ => return Err(usage.into()),
        }
    }
    let source = source.ok_or(usage)?;
    if source.starts_with('-') && source != "--synthetic" {
        return Err(usage.into());
    }
    let mut replay = Replay::new(with_model)?;
    if let Some(ms) = budget {
        replay.budget = ms;
    }
    if source == "--synthetic" {
        replay.synthetic()?;
    } else {
        if !fs::metadata(source)?.is_file() {
            return Err("expected a regular history file".into());
        }
        replay.history(BufReader::new(File::open(source)?))?;
    }
    replay.report.print(with_model, replay.budget);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_no_future_matches() {
        let mut replay = Replay::new(false).unwrap();
        replay.history(&b": 4:0;echo second\n: 1:0;echo first\n: 2:0;echo second\n: 3:0;echo first\n"[..]).unwrap();
        let [history, previous, ..] = replay.report.scores[0];
        assert_eq!((history.cases, history.top3, history.wrong), (4, 2, 3));
        assert_eq!((previous.shown, previous.top1), (1, 1));
        assert_eq!(replay.report.scores[1][0].cases, 2);
    }

    #[test]
    fn skipped_input_and_quoted_arguments() {
        let mut replay = Replay::new(false).unwrap();
        replay.history(&b" hidden\nexport KEY=test\ncmd \\\ncontinuation\necho 'a b'\necho 'a b'\n"[..]).unwrap();
        let history = replay.report.scores[0][0];
        assert_eq!((history.cases, history.top1, history.saved), (2, 1, 4));
        assert_eq!(prefix("echo 日本語"), "echo ");
        assert_eq!(prefix("日本語"), "日");
    }

    #[test]
    fn transfer_beats_history_only_after_two_successful_pairs() {
        let mut replay = Replay::new(false).unwrap();
        replay.history(&b"vim a.py\npython a.py\nvim b.py\npython b.py\nvim c.py\npython c.py\n"[..]).unwrap();
        let [history, previous, context, ..] = replay.report.scores[0];
        assert_eq!((history.top3, previous.top3, context.top1), (0, 0, 1));
        assert_eq!(context.saved, 3);
        assert_eq!(replay.report.scores[1][2].top1, 1);
    }

    #[test]
    fn competing_personal_rule_prevents_validation_on_a_tie() {
        let mut replay = Replay::new(false).unwrap();
        for _ in 0..2 {
            replay.patterns.observe("", None, Some("cargo test"), "cargo test --quiet", 1,
                |_, _| Ok(true)).unwrap();
        }
        for value in ["login", "payment"] {
            replay.observe(format!("git switch feature/{value}"), 0, "").unwrap();
            replay.observe(format!("cargo test {value}"), 0, "").unwrap();
        }
        let mut choices = vec![];
        replay.patterns.suggest("", Some("git switch feature/search"), "cargo test ", 1, &mut choices);
        assert_eq!(choices.iter().map(|c| c.line.as_str()).collect::<Vec<_>>(), ["cargo test --quiet"]);
    }

    #[test]
    fn chronological_component_validation() {
        let mut replay = Replay::new(false).unwrap();
        replay.history(&b"git switch feature/login\ncargo test login\ngit switch feature/payment\ncargo test payment\ngit switch feature/search\ncargo test search\n"[..]).unwrap();
        let scores = replay.report.scores[0];
        assert_eq!((scores[2].top1, scores[5].top1, scores[5].saved), (0, 1, 5));
    }

    #[test]
    fn failed_pairs_do_not_teach_a_rule() {
        for (from, to) in [(1, 0), (0, 1)] {
            let mut replay = Replay::new(false).unwrap();
            replay.observe("edit a".into(), 0, "").unwrap();
            replay.observe("run a".into(), 0, "").unwrap();
            replay.observe("edit b".into(), from, "").unwrap();
            replay.observe("run b".into(), to, "").unwrap();
            replay.observe("edit c".into(), 0, "").unwrap();
            replay.compare("run ", "run c").unwrap();
            assert_eq!(replay.report.scores[0][2].top3, 0);
        }
    }

    #[test]
    fn synthetic_ties_and_suppression() {
        let mut replay = Replay::new(false).unwrap();
        replay.synthetic().unwrap();
        assert_eq!(replay.report.requests, 1);
        let ambiguous = replay.report.scores[3][2];
        assert_eq!((ambiguous.shown, ambiguous.top3, ambiguous.saved), (0, 1, 3));
        let failures = replay.report.scores[2][2];
        assert_eq!((failures.cases, failures.targets, failures.top1, failures.wrong), (3, 2, 1, 0));
    }

    #[test]
    fn explicit_request_can_add_a_match_before_automatic_debounce() {
        let mut replay = Replay::new(false).unwrap();
        replay.budget = 150;
        let (client, server) = UnixStream::pair().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        replay.model = Some(BufReader::new(client));
        let mut state = super::super::evaluation::test_state("eval-worker");
        let (worker, jobs) = mpsc::channel();
        state.worker = Some(worker);
        let handle = thread::spawn(move || {
            let mut request = String::new();
            BufReader::new(&server).read_line(&mut request).unwrap();
            state.message(&server, &request.trim_end().split('\t').collect::<Vec<_>>()).unwrap();
            let Work::Evaluate(mut reply, prompt, input) = jobs.try_recv().unwrap() else { panic!() };
            assert_eq!(input, "pkg info ");
            assert!(prompt.contains("Missing package: adapter"));
            writeln!(reply, "{}", serde_json::json!([true, "pkg info adapter"])).unwrap();
        });
        replay.observe("pkg info widget".into(), 0, "").unwrap();
        replay.observe("buildctl diagnose".into(), 0, "Missing package: adapter").unwrap();
        replay.score("pkg info ", "pkg info adapter", true).unwrap();
        handle.join().unwrap();
        assert_eq!(replay.report.explicit.calls, 1);
        assert_eq!(replay.report.legacy_calls, 0);
    }

    #[test]
    fn explicit_reply_deadline_is_exclusive() {
        let miss = Outcome { shown: true, rank: None };
        let hit = miss.with_reply(1, "pkg info ", "pkg info adapter", "pkg info adapter".into());
        for (ms, correct) in [(149, 1), (150, 0)] {
            let mut s = Score::default();
            s.model(&[miss; 3], 7, Some((hit, ms)), 150);
            assert_eq!((s.top1, s.top3, s.llm_only, s.wrong), (0, correct, correct, 1));
        }
    }

    #[test]
    fn only_safe_additional_hits_count() {
        let mut report = Report::default();
        let expected = "pkg info widget";
        let absent = Outcome::new(&[], expected);
        let hit = absent.with_reply(0, "pkg info ", expected, expected.into());
        let groups = [true, true, true, false];
        report.add(groups, 6, [absent; 3], Some((hit, 499)), true, 500);
        report.add(groups, 6, [hit, absent, absent], Some((hit, 500)), true, 500);
        report.add(groups, 6, [hit; 3], Some((hit, 200)), false, 500);
        let fallback = report.scores[0][4];
        assert_eq!((fallback.calls, fallback.late, fallback.top1, fallback.llm_only), (2, 1, 2, 1));
        assert_eq!(report.scores[0][3].calls, 3);
        let model = report.scores[0][3];
        assert_eq!((model.llm_only, model.top1, model.saved), (1, 2, 10));
        let unsafe_line = "git push --force origin main";
        assert!(!absent.with_reply(0, "git push ", unsafe_line, unsafe_line.into()).shown);
    }
}
