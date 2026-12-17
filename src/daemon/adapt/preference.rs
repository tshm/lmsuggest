use super::*;
use std::collections::HashSet;
pub(in crate::daemon) mod dpo;

pub(in crate::daemon) const KIND: &str = "preferences";
type Key = [u8; 32];
struct Pair {
    context: Key,
    options: [Key; 2],
    winner: usize,
    remaining: usize,
    edited: bool,
    preprocess_us: u64,
    event: i64,
    scores: [f64; 2],
}

impl Pair {
    fn decode(row: &str) -> Result<Self> {
        let (context, options, winner, remaining, edited, preprocess_us, event, scores):
            (Key, [Key; 2], usize, usize, bool, u64, i64, [f64; 2]) = serde_json::from_str(row)?;
        if winner > 1 || options[0] == options[1] || remaining == 0 { return Err("invalid comparison".into()); }
        Ok(Self { context, options, winner, remaining, edited, preprocess_us, event, scores })
    }

    fn probe(&self, db: &Store) -> Result<Option<ProbeCase>> {
        let Some((root, line)) = db.preference_winner(self.event)? else { return Ok(None) };
        let prefix = replay::prefix(&line);
        if context_key(&root, prefix) != self.context || key(&line[prefix.len()..]) != self.options[self.winner] {
            return Ok(None);
        }
        let prior = db.preference_choices(self.event, &root, prefix)?;
        let mut lines = Vec::new();
        for option in self.options {
            let Some(text) = prior.iter().find(|s| s.strip_prefix(prefix).is_some_and(|suffix| key(suffix) == option))
                else { return Ok(None) };
            lines.push(text.clone());
        }
        Ok(Some(ProbeCase { root, prefix: prefix.into(), lines, pick: self.winner, scores: self.scores.to_vec() }))
    }
}

fn key(text: &str) -> Key { Sha256::digest(text).into() }

fn context_key(root: &str, prefix: &str) -> Key {
    Sha256::new().chain_update(root).chain_update([0]).chain_update(prefix).finalize().into()
}

fn features(root: &str, prefix: &str, a: &str, b: &str) -> (Key, [Key; 2]) {
    (context_key(root, prefix), [key(&a[prefix.len()..]), key(&b[prefix.len()..])])
}

pub(in crate::daemon) struct Choice {
    context: Key,
    candidates: [Key; 2],
    prefix_len: usize,
    accepted: usize,
    manual: bool,
    preprocess_us: u64,
    scores: [f64; 2],
}

impl Choice {
    pub(in crate::daemon) fn capture(session: &Session, id: &str, revision: &str, accepted: &str) -> Option<Self> {
        let r = session.request.as_ref()?;
        if session.gap || r.input.starts_with("cd ") || r.id != id || r.revision != revision.parse::<usize>().ok()? || r.tied || r.deferred
            || r.input.is_empty() || r.lines.len() != 2 || r.input.contains(crate::SHELL_OPERATORS) { return None; }
        let why = session.explanation.as_ref()?;
        if why.filtered > 0 || why.ranks.len() != 2 || why.ranks.iter().any(|rank|
            !matches!(rank.source, Source::History | Source::Project) || rank.selection.is_some()) { return None; }
        let accepted = r.lines.iter().position(|line| line == accepted)?;
        if r.lines.iter().any(|line| is_ssh(line) || replay::prefix(line) != r.input) { return None; }
        let root = project(&r.cwd);
        let start = Instant::now();
        let (context, candidates) = features(root, &r.input, &r.lines[0], &r.lines[1]);
        Some(Self {
            context, candidates, preprocess_us: start.elapsed().as_micros() as u64,
            prefix_len: r.input.len(), accepted, manual: r.cycles > 0,
            scores: [why.ranks[0].score, why.ranks[1].score],
        })
    }

    pub(in crate::daemon) fn finish(self, db: &Store, root: &str, line: &str, origin: &str, original: &str) -> Result<()> {
        let Some(prefix) = line.get(..self.prefix_len) else { return Ok(()) };
        if context_key(root, prefix) != self.context { return Ok(()); }
        let Some(old) = original.strip_prefix(prefix) else { return Ok(()) };
        if key(old) != self.candidates[self.accepted] { return Ok(()); }
        let suffix = &line[self.prefix_len..];
        let Some(winner) = self.candidates.iter().position(|&k| k == key(suffix)) else { return Ok(()) };
        let edit = origin == "edited" && winner != self.accepted;
        if edit || (origin == "accepted" && self.manual && winner == self.accepted) {
            let pair = (self.context, self.candidates, winner, suffix.chars().count(), edit,
                self.preprocess_us, db.preference_event(), self.scores);
            db.lesson(KIND, &format!("v3:{}", serde_json::to_string(&pair)?))?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Votes(HashMap<(Key, Key), i32>);
impl Votes {
    fn fit(&mut self, pair: &Pair) {
        for (i, y) in pair.options.into_iter().enumerate() {
            *self.0.entry((pair.context, y)).or_default() += if pair.winner == i { 1 } else { -1 };
        }
    }
    fn pick(&self, pair: &Pair) -> usize {
        let score = |y| self.0.get(&(pair.context, y)).copied().unwrap_or_default();
        usize::from(score(pair.options[1]) > score(pair.options[0]))
    }
}

pub(in crate::daemon) fn evaluate(with_dpo: bool) -> Result<()> {
    crate::private_dir()?;
    let db = Store::open(&home().join("history.sqlite3"))?;
    let (epoch, rows) = db.lessons(KIND)?.ok_or("no consent: learn preferences on")?;
    // Earlier records did not prove live eligibility or measure preprocessing.
    let pairs = rows.iter().filter_map(|row| row.strip_prefix("v3:")).map(Pair::decode).collect::<Result<Vec<_>>>()?;
    let n = pairs.len();
    if n != rows.len() { println!("excluded legacy comparisons={}", rows.len() - n); }
    let edits = pairs.iter().filter(|p| p.edited).count();
    let contexts = pairs.iter().map(|p| p.context).collect::<HashSet<_>>().len();
    let second = pairs.iter().filter(|p| p.winner == 1).count();
    println!("pairs={n} selections={} corrections={edits} contexts={contexts} second={second} bias={} (explicit comparisons only)",
        n-edits, if contexts < 2 || second == 0 || second == n { "concentrated" } else { "selection-conditioned" });
    if n < 10 { println!("insufficient preferences: {n}/10"); return Ok(()); }
    let train = n * 3 / 5;
    let mut votes = Votes::default();
    let mut policy = dpo::Dpo::default();
    for pair in &pairs[..train] {
        votes.fit(pair);
        if with_dpo { policy.fit(pair); }
    }
    let blob = if with_dpo {
        let blob = policy.encode()?;
        policy = dpo::Dpo::load(&blob)?;
        blob
    } else { String::new() };
    let mut light = [Comparison::default(), Comparison::default()];
    let mut reference = [Comparison::default(), Comparison::default()];
    let mut optimized = [Comparison::default(), Comparison::default()];
    let mut versus_light = [Comparison::default(), Comparison::default()];
    let mut sample = None;
    for (i, pair) in pairs.iter().enumerate().skip(train) {
        let part = usize::from(i >= n * 4 / 5);
        let rank = |pick| Some(usize::from(pick != pair.winner));
        let start = Instant::now();
        let base = rank(0);
        reference[part].add([base, base], pair.remaining, start, start);
        let cost = Duration::from_micros(pair.preprocess_us);
        let start = Instant::now().checked_sub(cost).ok_or("invalid preprocessing duration")?;
        let voted = rank(votes.pick(pair));
        light[part].add([base, voted], pair.remaining, start, start);
        if with_dpo {
            let start = Instant::now().checked_sub(cost).ok_or("invalid preprocessing duration")?;
            let chosen = rank(policy.pick(&pair.context, &pair.options));
            optimized[part].add([base, chosen], pair.remaining, start, start);
            versus_light[part].add([voted, chosen], pair.remaining, start, start);
            if part == 1 && sample.is_none() && chosen == Some(0) && pair.winner == 1 {
                sample = pair.probe(&db)?;
            }
        }
    }
    let mut report = format!("pairs={n} train={train} contexts={contexts} second={second}");
    let mut passed = true;
    for (name, scores) in [("base", &mut reference), ("light", &mut light), ("dpo", &mut optimized), ("vs-light", &mut versus_light)] {
        let (valid, validation) = scores[0].report();
        let (better, test) = scores[1].report();
        report.push_str(&format!(" {name} validation=[{validation}] test=[{test}]"));
        if name == "light" && !with_dpo { println!("{report} not applied"); return Ok(()); }
        if matches!(name, "dpo" | "vs-light") { passed &= valid && better; }
    }
    passed = passed && sample.is_some_and(|case| probe::gate(KIND, dpo::BASE_ID, &blob, &case, &mut report));
    let version = db.publish(KIND, &epoch, dpo::BASE_ID, &blob, &report, passed)?
        .ok_or("consent changed; discarded")?;
    println!("dpo version={version} {report} eligible={passed} not applied");
    Ok(())
}
