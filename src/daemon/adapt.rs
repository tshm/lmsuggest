use super::*;
pub(super) mod live;
pub(super) mod preference;
use sha2::{Digest, Sha256};

// The fixed base is the native history ranker's logits, not an arbitrary GGUF.
// The two factors add B[continuation] · A[prefix] to a frozen logit.
const BASE: &str = "history-v1-sha256-128-r2";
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
    fn add(&mut self, before: bool, after: bool, keys: usize, start: Instant, inference: Instant) {
        self.elapsed.push((inference.elapsed().as_micros(), start.elapsed().as_micros()));
        self.n += 1;
        for (i, hit) in [before, after].into_iter().enumerate() {
            self.hits[i] += usize::from(hit);
            if hit { self.keys[i] += keys; }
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

// Add the measured ranking overhead conservatively to the full isolated PTY time.
fn gate(scores: &[Comparison], report: &mut String) -> bool {
    let probe = || -> Option<(u128, u128)> {
        let out = std::process::Command::new("python3").args(["-I", "-c", include_str!("probe.py")])
            .arg(std::env::current_exe().ok()?).output().ok()?;
        if !out.status.success() { return None; }
        let text = std::str::from_utf8(&out.stdout).ok()?;
        let (echo, display) = text.trim().split_once(' ')?;
        Some((echo.parse().ok()?, display.parse().ok()?))
    };
    let Some((echo, display)) = probe() else { report.push_str(" pty=unmeasured"); return false };
    let extra = scores.iter().flat_map(|s| &s.elapsed).map(|t| t.0).max().unwrap_or(u128::MAX);
    report.push_str(&format!(" pty_n=10 echo_max_us={echo} ghost_max_us={display} adapter_max_us={extra}"));
    echo.saturating_add(extra) < 5000 && display.saturating_add(extra) <= 30000
}

type Scores = HashMap<String, [f64; 2]>;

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
    Ok(format!("causal-v1:{:x}", digest.finalize()))
}

fn causal_train(path: &Path, rows: &[String]) -> Result<(String, Scores)> {
    use std::process::{Command, Stdio};
    let mut examples = Vec::new();
    for row in rows {
        let (line, _, _): (String, String, u64) = serde_json::from_str(row)?;
        let prefix = replay::prefix(&line);
        if !prefix.is_empty() { examples.push((prefix.to_string(), line[prefix.len()..].to_string())); }
    }
    let mut child = Command::new("python3").args(["-I", "-c", include_str!("lora.py")]).arg(path)
        .env("HF_HUB_OFFLINE", "1").env("HF_HUB_DISABLE_TELEMETRY", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let sent = serde_json::to_writer(child.stdin.take().unwrap(), &examples);
    let output = child.wait_with_output()?;
    if !output.status.success() { return Err("causal training failed: check local model, tokenizer, CPU torch and transformers".into()); }
    sent?;
    let weights = String::from_utf8(output.stdout)?;
    let (_, _, scores): (serde_json::Value, serde_json::Value, Scores) = serde_json::from_str(&weights)?;
    Ok((weights, scores))
}

fn causal_pick(scores: &Scores, prefix: &str, items: &[Candidate]) -> [usize; 2] {
    let mut top = [0; 2];
    let mut best = [f64::NEG_INFINITY; 2];
    for (i, c) in items.iter().take(CHOICE_LIMIT).enumerate() {
        if replay::prefix(&c.line) != prefix { return [0; 2]; }
        let Some(pair) = scores.get(&format!("{:x}", Sha256::digest(&c.line))) else { return [0; 2] };
        for k in 0..2 {
            if pair[k] > best[k] { best[k] = pair[k]; top[k] = i; }
        }
    }
    top
}

pub(super) fn evaluate(args: &[String]) -> Result<()> {
    let causal = std::env::var_os("LMSUGGEST_BASE").map(std::path::PathBuf::from);
    let base = match &causal {
        Some(path) => causal_id(path)?,
        None => BASE.into(),
    };
    if args.len() > 1 || args.first().is_some_and(|expected| expected != &base) { return Err("incompatible adapter base".into()); }
    crate::private_dir()?;
    let store = Store::open(&home().join("history.sqlite3"))?;
    let (epoch, rows) = store.lessons("lora")?.ok_or("no consent: learn lora on")?;
    let n = rows.len();
    if n < 10 { println!("insufficient typed successes: {n}/10"); return Ok(()); }
    let train = n * 3 / 5;
    let validation = n * 4 / 5;
    let history = Store::open(Path::new(":memory:"))?;
    let mut adapter = Adapter::new();
    let compiled = if let Some(path) = &causal {
        let trained = causal_train(path, &rows[..train])?;
        if causal_id(path)? != base { return Err("base changed during training".into()); }
        Some(trained)
    } else { None };
    let mut scores = [Comparison::default(), Comparison::default()];
    let mut deployed = [Comparison::default(), Comparison::default()];
    let mut updates = 0;
    for (i, data) in rows.iter().enumerate() {
        let (line, root, stamp): (String, String, u64) = serde_json::from_str(data)?;
        let prefix = replay::prefix(&line);
        let start = Instant::now();
        let mut items = vec![];
        history.rank(&mut items, prefix, &root, None, stamp)?;
        let removed = select(&mut items, prefix);
        items.truncate(CHOICE_LIMIT);
        if removed == 0 && comparable(prefix, &items) {
            if i < train {
                if let Some(target) = items.iter().find(|c| c.line == line && compiled.is_none()) {
                    let x = slot(prefix);
                    let y = slot(&line[prefix.len()..]);
                    for other in items.iter().filter(|c| c.line != line) {
                        updates += usize::from(adapter.step(x, y, slot(&other.line[prefix.len()..]), (target.rank.score - other.rank.score) / 8.));
                    }
                }
            } else {
                let inference = Instant::now();
                let [before, pick] = match &compiled {
                    Some((_, scores)) => causal_pick(scores, prefix, &items),
                    None => [0, adapter.pick(prefix, &items)],
                };
                let part = usize::from(i >= validation);
                let keys = line[prefix.len()..].chars().count().saturating_sub(1);
                scores[part].add(items[before].line == line, items[pick].line == line, keys, start, inference);
                if compiled.is_some() { deployed[part].add(items[0].line == line, items[pick].line == line, keys, start, inference); }
            }
        }
        let event = Event { command: line, cwd: String::new(), status: 0, output: String::new(), incomplete: false, age: 0, same_session: true };
        history.record(&event, &root, None, stamp, Some("typed"))?;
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
    eligible = eligible && gate(&scores, &mut report);
    let weights = match compiled {
        Some((weights, _)) => weights,
        None => serde_json::to_string(&(adapter.a, adapter.b))?,
    };
    let version = store.publish("lora", &epoch, &base, &weights, &report, eligible)?.ok_or("consent changed; discarded")?;
    println!("lora version={version} base={base} {report} eligible={eligible} not applied");
    Ok(())
}
