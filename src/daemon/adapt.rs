use super::*;
pub(super) mod live;
pub(super) mod preference;
mod probe;
mod unseen;
use sha2::{Digest, Sha256};

// The fixed base is the native history ranker's logits, not an arbitrary GGUF.
// The two factors add B[continuation] · A[prefix] to a frozen logit.
const BASE: &str = "history-v2-sha256-128-r2";
const WIDTH: usize = 128;
type Factors = Vec<[f64; 2]>;
struct Adapter { a: Factors, b: Factors }

fn slot(text: &str) -> usize { usize::from(Sha256::digest(text)[0]) % WIDTH }

fn comparable(input: &str, items: &[Candidate]) -> bool {
    !input.is_empty() && !input.starts_with("cd ") && !input.contains(crate::SHELL_OPERATORS)
        && items.len() >= 2 && !tied(items) && items.iter().all(|c|
            matches!(c.rank.source, Source::History | Source::Project)
                && replay::prefix(&c.line) == input && !is_ssh(&c.line))
}

impl Adapter {
    fn new() -> Self {
        let a = (0..WIDTH).map(|i| [0.5, if i % 2 == 0 { 0.5 } else { -0.5 }]).collect();
        Self { a, b: vec![[0.; 2]; WIDTH] }
    }
    fn decode(weights: &str) -> Result<Self> {
        let (a, b): (Factors, Factors) = serde_json::from_str(weights)?;
        if a.len() != WIDTH || b.len() != WIDTH { return Err("invalid adapter dimensions".into()); }
        Ok(Self { a, b })
    }
    fn delta(&self, x: usize, y: usize) -> f64 {
        self.a[x][0] * self.b[y][0] + self.a[x][1] * self.b[y][1]
    }
    fn step(&mut self, x: usize, winner: usize, loser: usize, margin: f64) -> bool {
        if winner == loser { return false; }
        let diff = margin + self.delta(x, winner) - self.delta(x, loser);
        let update = 0.3 / (1. + diff.exp());
        for k in 0..2 {
            let dx = update * (self.b[winner][k] - self.b[loser][k]);
            let dy = update * self.a[x][k];
            self.a[x][k] += dx;
            self.b[winner][k] += dy;
            self.b[loser][k] -= dy;
        }
        true
    }
    fn pick(&self, prefix: &str, items: &[Candidate]) -> usize {
        let x = slot(prefix);
        let mut top = 0;
        let mut best = f64::NEG_INFINITY;
        for (i, c) in items.iter().take(CHOICE_LIMIT).enumerate() {
            let score = c.rank.score / 8. + self.delta(x, slot(&c.line[prefix.len()..]));
            if score > best { top = i; best = score; }
        }
        top
    }
}

#[derive(Default)]
struct Comparison {
    n: usize,
    hits: [usize; 2],
    keys: [usize; 2],
    gained: usize,
    lost: usize,
    elapsed: Vec<(u128, u128)>,
}

impl Comparison {
    fn add(&mut self, outcomes: [Outcome; 2], remaining: usize, start: Instant, inference: Instant) {
        self.elapsed.push((inference.elapsed().as_micros(), start.elapsed().as_micros()));
        self.count(outcomes, remaining);
    }
    fn count(&mut self, outcomes: [Outcome; 2], remaining: usize) {
        self.n += 1;
        let [before, after] = outcomes.map(Outcome::correct);
        for (i, outcome) in outcomes.into_iter().enumerate() {
            self.hits[i] += usize::from(outcome.correct());
            self.keys[i] += outcome.saved_keys(remaining);
        }
        self.gained += usize::from(!before && after);
        self.lost += usize::from(before && !after);
    }
    fn report(&mut self) -> (bool, String) {
        if self.n == 0 { return (false, "insufficient comparable examples".into()); }
        let p95 = (self.n * 95).div_ceil(100) - 1;
        self.elapsed.sort_unstable();
        let extra = self.elapsed[p95].0;
        self.elapsed.sort_unstable_by_key(|t| t.1);
        let total = self.elapsed[p95].1;
        let passed = self.keys[1] > self.keys[0] && self.hits[1] >= self.hits[0] && extra < 5000 && total <= 30000;
        let result = if passed { "improved" } else if self.keys[1] < self.keys[0] || self.hits[1] < self.hits[0] { "regressed" } else { "no-improvement" };
        (passed, format!("{result} n={} base_wrong={} wrong={} base_keys={} net_keys={} gained={} lost={} rank_p95_us={extra} replay_p95_us={total}",
            self.n, self.n-self.hits[0], self.n-self.hits[1], self.keys[0], self.keys[1], self.gained, self.lost))
    }
}

#[test]
fn swapping_long_and_short_second_choices_does_not_improve_net_savings() {
    let mut score = Comparison::default();
    let start = Instant::now();
    score.add([Outcome::at(1), Outcome::at(0)], 30, start, start);
    score.add([Outcome::at(0), Outcome::at(1)], 4, start, start);
    assert_eq!(score.keys, [30, 30]);
    assert!(!score.report().0);
}

struct ProbeCase {
    root: String,
    prefix: String,
    lines: Vec<String>,
    pick: usize,
    scores: Vec<f64>,
}

type Lesson = (String, String, Vec<([u8; 32], f64)>);
type Scores = HashMap<String, [f64; 2]>;

// Snapshot the real fast ranking before the execution changes history or patterns.
// Only earlier consenting executions can resolve these digests during replay.
pub(super) fn observe(fast: &Fast<'_>, ctx: &Context<'_>, patterns: &Patterns, work: &Workflows, line: &str) -> Result<()> {
    let mut ranking = Vec::new();
    if !fast.gap && !ctx.input.is_empty() {
        let (mut items, filtered, column) = fast.enhanced(ctx, patterns, work)?;
        items.truncate(CHOICE_LIMIT);
        if model_allowed_in_context(ctx, tied(&items), filtered, column) && comparable(ctx.input, &items) {
            ranking = items.iter().map(|c| (<[u8; 32]>::from(Sha256::digest(&c.line)), c.rank.score)).collect();
        }
    }
    fast.db.lesson("lora", &format!("v2:{}", serde_json::to_string(&(line, fast.root, ranking))?))?;
    Ok(())
}

fn causal_id(path: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    let mut files = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
    files.sort_by_key(|entry| entry.file_name());
    for entry in files {
        let file = entry.path();
        if !file.is_file() { continue; }
        digest.update(entry.file_name().as_encoded_bytes());
        let mut reader = File::open(file)?;
        digest.update(reader.metadata()?.len().to_le_bytes());
        io::copy(&mut reader, &mut digest)?;
    }
    Ok(format!("causal-v2:{:x}", digest.finalize()))
}

fn causal_run(path: &Path, rows: &[Lesson], trials: Option<&[(&str, Vec<&str>)]>) -> Result<Vec<u8>> {
    use std::process::{Command, Stdio};
    let mut examples = Vec::new();
    for (line, _, _) in rows {
        let prefix = replay::prefix(line);
        if !prefix.is_empty() { examples.push((prefix, &line[prefix.len()..])); }
    }
    let mut child = Command::new("python3").args(["-I", "-c", include_str!("lora.py")]).arg(path)
        .env("HF_HUB_OFFLINE", "1").env("HF_HUB_DISABLE_TELEMETRY", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let sent = serde_json::to_writer(child.stdin.take().unwrap(), &(examples, trials));
    let output = child.wait_with_output()?;
    if !output.status.success() { return Err("causal training failed: check local model, tokenizer, CPU torch and transformers".into()); }
    sent?;
    Ok(output.stdout)
}

fn causal_train(path: &Path, rows: &[Lesson]) -> Result<(String, Scores)> {
    let weights = String::from_utf8(causal_run(path, rows, None)?)?;
    let (_, _, scores): (serde_json::Value, serde_json::Value, Scores) = serde_json::from_str(&weights)?;
    Ok((weights, scores))
}

fn causal_pick(scores: &Scores, prefix: &str, items: &[Candidate]) -> Option<[usize; 2]> {
    let mut top = [0; 2];
    let mut best = [f64::NEG_INFINITY; 2];
    for (i, c) in items.iter().take(CHOICE_LIMIT).enumerate() {
        if replay::prefix(&c.line) != prefix { return None; }
        let pair = scores.get(&format!("{:x}", Sha256::digest(&c.line)))?;
        for k in 0..2 {
            if pair[k] > best[k] { best[k] = pair[k]; top[k] = i; }
        }
    }
    Some(top)
}

fn resolve(history: &HashMap<[u8; 32], &str>, ranking: &[([u8; 32], f64)], prefix: &str) -> Option<Vec<Candidate>> {
    let items = ranking.iter().map(|(key, score)| history.get(key).map(|prior|
        Candidate::new((*prior).into(), "history".into(), *score).sourced(Source::Project))).collect::<Option<Vec<_>>>()?;
    comparable(prefix, &items).then_some(items)
}

pub(super) fn evaluate(args: &[String]) -> Result<()> {
    let causal = std::env::var_os("LMSUGGEST_BASE").map(std::path::PathBuf::from);
    let base = match &causal {
        Some(path) => causal_id(path)?,
        None => BASE.into(),
    };
    let generalize = args == ["--unseen"];
    if generalize && causal.is_none() { return Err(format!("--unseen requires a local LMSUGGEST_BASE\n{}", crate::help::EVAL).into()); }
    if !generalize && args.first().is_some_and(|expected| expected != &base) {
        return Err(format!("incompatible adapter base\n{}", crate::help::EVAL).into());
    }
    crate::private_dir()?;
    let store = Store::open(&home().join("history.sqlite3"))?;
    let (epoch, rows) = store.lessons("lora")?.ok_or("no consent: learn lora on")?;
    let rows = rows.iter().filter_map(|s| s.strip_prefix("v2:"))
        .map(serde_json::from_str).collect::<serde_json::Result<Vec<Lesson>>>()?;
    let n = rows.len();
    if n < 10 { println!("insufficient typed successes: {n}/10"); return Ok(()); }
    let train = n * 3 / 5;
    let validation = n * 4 / 5;
    if generalize {
        let path = causal.as_deref().unwrap();
        let report = unseen::evaluate(path, &rows, train, validation)?;
        if causal_id(path)? != base { return Err("base changed during evaluation".into()); }
        if !store.consent_matches("lora", &epoch)? { return Err("consent changed; discarded".into()); }
        println!("offline only; no adapter saved or applied; base={base} events={n} train={train} validation={} test={}\nrank=2 epochs=3 optimizer=AdamW lr=0.025 seed=0 adjustment=add-one-train-suffix\n{report}",
            validation - train, n - validation);
        return Ok(());
    }
    let mut history = HashMap::<[u8; 32], &str>::new();
    let mut sample = None;
    let mut weights = String::new();
    let mut adapter = Adapter::new();
    let compiled = if let Some(path) = &causal {
        let trained = causal_train(path, &rows[..train])?;
        if causal_id(path)? != base { return Err("base changed during training".into()); }
        Some(trained)
    } else { None };
    let mut scores = [Comparison::default(), Comparison::default()];
    let mut deployed = [Comparison::default(), Comparison::default()];
    let mut updates = 0;
    for (i, (line, root, ranking)) in rows.iter().enumerate() {
        if i == train && compiled.is_none() {
            weights = serde_json::to_string(&(&adapter.a, &adapter.b))?;
            adapter = Adapter::decode(&weights)?;
        }
        let prefix = replay::prefix(line);
        let start = Instant::now();
        if let Some(items) = resolve(&history, ranking, prefix) {
            if i < train {
                if let Some(target) = items.iter().find(|c| c.line == *line && compiled.is_none()) {
                    let x = slot(prefix);
                    let y = slot(&line[prefix.len()..]);
                    for other in items.iter().filter(|c| c.line != *line) {
                        updates += usize::from(adapter.step(x, y, slot(&other.line[prefix.len()..]), (target.rank.score - other.rank.score) / 8.));
                    }
                }
            } else {
                let inference = Instant::now();
                let [before, pick] = match &compiled {
                    Some((_, scores)) => causal_pick(scores, prefix, &items).unwrap_or_default(),
                    None => [0, adapter.pick(prefix, &items)],
                };
                let part = usize::from(i >= validation);
                let remaining = line[prefix.len()..].chars().count();
                let original = Outcome::new(&items, line);
                let chosen = original.promote(pick);
                scores[part].add([original.promote(before), chosen], remaining, start, inference);
                if compiled.is_some() { deployed[part].add([original, chosen], remaining, start, inference); }
                if part == 1 && sample.is_none() && pick > 0 && chosen.correct() {
                    sample = Some(ProbeCase {
                        root: root.clone(), prefix: prefix.into(), pick,
                        lines: items.iter().map(|c| c.line.clone()).collect(),
                        scores: items.iter().map(|c| c.rank.score).collect(),
                    });
                }
            }
        }
        history.insert(Sha256::digest(line).into(), line);
    }
    if (compiled.is_none() && updates == 0) || scores.iter().any(|s| s.n == 0) { println!("insufficient comparable examples: events={n}"); return Ok(()); }
    let (valid, validation_report) = scores[0].report();
    let (passed, test) = scores[1].report();
    let mut report = format!("events={n} train={train} validation=[{validation_report}] test=[{test}]");
    let mut eligible = valid && passed;
    if compiled.is_some() {
        for score in &mut deployed {
            let (better, detail) = score.report();
            eligible &= better;
            report.push_str(&format!(" vs-fast=[{detail}]"));
        }
    }
    if let Some((blob, _)) = compiled { weights = blob; }
    eligible = eligible && sample.is_some_and(|case| probe::gate("lora", &base, &weights, &case, &mut report));
    let version = store.publish("lora", &epoch, &base, &weights, &report, eligible)?.ok_or("consent changed; discarded")?;
    println!("lora version={version} base={base} {report} eligible={eligible} not applied");
    Ok(())
}
