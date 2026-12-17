use super::*;
use std::collections::HashSet;

pub(in crate::daemon) const KIND: &str = "preferences";
type Key = [u8; 32];
// Project + prefix, first and second continuation, winner index, remaining keys, edit.
type Pair = (Key, Key, Key, usize, usize, bool);

fn key(text: &str) -> Key { Sha256::digest(text).into() }

pub(in crate::daemon) struct Choice {
    context: Key,
    candidates: [Key; 2],
    prefix_len: usize,
    accepted: usize,
    manual: bool,
}

impl Choice {
    pub(in crate::daemon) fn capture(session: &Session, id: &str, revision: &str, accepted: &str) -> Option<Self> {
        let r = session.request.as_ref()?;
        if r.id != id || r.revision != revision.parse::<usize>().ok()? || r.tied || r.deferred
            || r.input.is_empty() || r.lines.len() != 2 || r.input.contains(crate::SHELL_OPERATORS) { return None; }
        let why = session.explanation.as_ref()?;
        if why.filtered > 0 || why.ranks.len() != 2 || why.ranks.iter().any(|rank|
            !matches!(rank.source, Source::History | Source::Project) || rank.reason.contains("model selection")) { return None; }
        let accepted = r.lines.iter().position(|line| line == accepted)?;
        if r.lines.iter().any(|line| is_ssh(line) || replay::prefix(line) != r.input) { return None; }
        let len = r.input.len();
        Some(Self {
            context: key(&format!("{}\0{}", project(&r.cwd), r.input)),
            candidates: [key(&r.lines[0][len..]), key(&r.lines[1][len..])],
            prefix_len: len, accepted, manual: r.cycles > 0,
        })
    }

    pub(in crate::daemon) fn finish(self, db: &Store, root: &str, line: &str, origin: &str, original: &str) -> Result<()> {
        let Some(prefix) = line.get(..self.prefix_len) else { return Ok(()) };
        if key(&format!("{root}\0{prefix}")) != self.context { return Ok(()); }
        let Some(old) = original.strip_prefix(prefix) else { return Ok(()) };
        if key(old) != self.candidates[self.accepted] { return Ok(()); }
        let suffix = &line[self.prefix_len..];
        let Some(winner) = self.candidates.iter().position(|&k| k == key(suffix)) else { return Ok(()) };
        let edit = origin == "edited" && winner != self.accepted;
        if edit || (origin == "accepted" && self.manual && winner == self.accepted) {
            let pair: Pair = (self.context, self.candidates[0], self.candidates[1], winner, suffix.chars().count(), edit);
            db.lesson(KIND, &serde_json::to_string(&pair)?)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Votes(HashMap<(Key, Key), i32>);
impl Votes {
    fn fit(&mut self, pair: &Pair) {
        for (i, y) in [pair.1, pair.2].into_iter().enumerate() {
            *self.0.entry((pair.0, y)).or_default() += if pair.3 == i { 1 } else { -1 };
        }
    }
    fn pick(&self, pair: &Pair) -> usize {
        let score = |y| self.0.get(&(pair.0, y)).copied().unwrap_or_default();
        usize::from(score(pair.2) > score(pair.1))
    }
}

pub(in crate::daemon) fn evaluate() -> Result<()> {
    crate::private_dir()?;
    let db = Store::open(&home().join("history.sqlite3"))?;
    let (_, rows) = db.lessons(KIND)?.ok_or("no consent: learn preferences on")?;
    let n = rows.len();
    let mut pairs = Vec::with_capacity(n);
    for row in rows {
        let pair: Pair = serde_json::from_str(&row)?;
        if pair.3 > 1 || pair.1 == pair.2 || pair.4 == 0 { return Err("invalid comparison".into()); }
        pairs.push(pair);
    }
    let edits = pairs.iter().filter(|p| p.5).count();
    let contexts = pairs.iter().map(|p| p.0).collect::<HashSet<_>>().len();
    let second = pairs.iter().filter(|p| p.3 == 1).count();
    println!("pairs={n} selections={} corrections={edits} contexts={contexts} second={second} bias={} (explicit comparisons only)",
        n-edits, if contexts < 2 || second == 0 || second == n { "concentrated" } else { "selection-conditioned" });
    if n < 10 { println!("insufficient preferences: {n}/10"); return Ok(()); }
    let train = n * 3 / 5;
    let mut votes = Votes::default();
    let mut scores = [Comparison::default(), Comparison::default()];
    for (i, pair) in pairs.iter().enumerate() {
        if i < train { votes.fit(pair); continue; }
        let start = Instant::now();
        let pick = votes.pick(pair);
        scores[usize::from(i >= n * 4 / 5)].add(pair.3 == 0, pick == pair.3, pair.4.saturating_sub(1), start, start);
    }
    println!("light train={train} validation=[{}] test=[{}] not applied", scores[0].report().1, scores[1].report().1);
    Ok(())
}
