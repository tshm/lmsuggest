use super::*;
use sha2::{Digest, Sha256};

// The fixed base is the native history ranker's logits, not an arbitrary GGUF.
// The two factors add B[continuation] · A[prefix] to a frozen logit.
const BASE: &str = "history-v1-sha256-128-r2";
const WIDTH: usize = 128;
type Factors = Vec<[f64; 2]>;
struct Adapter { a: Factors, b: Factors }

fn slot(text: &str) -> usize { usize::from(Sha256::digest(text)[0]) % WIDTH }

impl Adapter {
    fn new() -> Self {
        let a = (0..WIDTH).map(|i| [0.5, if i % 2 == 0 { 0.5 } else { -0.5 }]).collect();
        Self { a, b: vec![[0.; 2]; WIDTH] }
    }
    fn delta(&self, x: usize, y: usize) -> f64 {
        self.a[x][0] * self.b[y][0] + self.a[x][1] * self.b[y][1]
    }
    fn step(&mut self, x: usize, winner: usize, loser: usize, margin: f64) {
        if winner == loser { return; }
        let diff = margin + self.delta(x, winner) - self.delta(x, loser);
        let update = 0.3 / (1. + diff.exp());
        for k in 0..2 {
            let dx = update * (self.b[winner][k] - self.b[loser][k]);
            let dy = update * self.a[x][k];
            self.a[x][k] += dx;
            self.b[winner][k] += dy;
            self.b[loser][k] -= dy;
        }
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

pub(super) fn evaluate(args: &[String]) -> Result<()> {
    if args.len() > 1 || args.first().is_some_and(|base| base != BASE) { return Err("incompatible history base".into()); }
    crate::private_dir()?;
    let store = Store::open(&home().join("history.sqlite3"))?;
    let (epoch, rows) = store.lessons("lora")?.ok_or("no consent: learn lora on")?;
    let n = rows.len();
    if n < 10 { println!("insufficient typed successes: {n}/10"); return Ok(()); }
    let train = n * 3 / 5;
    let validation = n * 4 / 5;
    let history = Store::open(Path::new(":memory:"))?;
    let mut adapter = Adapter::new();
    let mut scores = [Comparison::default(), Comparison::default()];
    let mut updates = 0;
    for (i, data) in rows.iter().enumerate() {
        let (line, root, stamp): (String, String, u64) = serde_json::from_str(data)?;
        let prefix = replay::prefix(&line);
        let start = Instant::now();
        let mut items = vec![];
        history.rank(&mut items, prefix, &root, None, stamp)?;
        let removed = select(&mut items, prefix);
        items.truncate(CHOICE_LIMIT);
        if !prefix.is_empty() && removed == 0 && items.len() >= 2 && !tied(&items) {
            if i < train {
                if let Some(target) = items.iter().find(|c| c.line == line) {
                    let x = slot(prefix);
                    let y = slot(&line[prefix.len()..]);
                    for other in items.iter().filter(|c| c.line != line) {
                        adapter.step(x, y, slot(&other.line[prefix.len()..]), (target.rank.score - other.rank.score) / 8.);
                        updates += 1;
                    }
                }
            } else {
                let inference = Instant::now();
                let pick = adapter.pick(prefix, &items);
                scores[usize::from(i >= validation)].add(items[0].line == line, items[pick].line == line,
                    line[prefix.len()..].chars().count().saturating_sub(1), start, inference);
            }
        }
        let event = Event { command: line, cwd: String::new(), status: 0, output: String::new(), incomplete: false, age: 0, same_session: true };
        history.record(&event, &root, None, stamp, Some("typed"))?;
    }
    if updates == 0 || scores.iter().any(|s| s.n == 0) { println!("insufficient comparable examples: events={n}"); return Ok(()); }
    let (valid, validation_report) = scores[0].report();
    let (passed, test) = scores[1].report();
    let report = format!("events={n} train={train} validation=[{validation_report}] test=[{test}]");
    let weights = serde_json::to_string(&(adapter.a, adapter.b))?;
    let version = store.publish("lora", &epoch, BASE, &weights, &report, valid && passed)?.ok_or("consent changed; discarded")?;
    println!("lora version={version} base={BASE} {report} eligible={} not applied", valid && passed);
    Ok(())
}
