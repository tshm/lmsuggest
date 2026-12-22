use super::*;
use std::collections::HashSet;
use std::fmt::Write;

const KNOWN: usize = 0;
const NEW_VALUE: usize = 1;
const NEW_COMBINATION: usize = 2;
const GROUPS: [&str; 3] = ["known", "unseen-value", "unseen-combination"];
const KNOWN_ONLY: usize = 1;
const POLICIES: [&str; 5] = ["fast", "known-only", "base", "lora", "frequency-adjusted"];

struct Case<'a> {
    prefix: &'a str,
    items: Vec<Candidate>,
    original: Outcome,
    remaining: usize,
    part: usize,
    group: usize,
    replay_ns: u128,
}

#[derive(Default)]
struct Group {
    scores: [Comparison; POLICIES.len()],
    elapsed: [u128; POLICIES.len()],
    excluded: usize,
    unreachable: usize,
    fallback: usize,
}

type Ranking = Option<([usize; 3], [u128; 3])>;

pub(super) fn evaluate(path: &Path, rows: &[Lesson], train: usize, validation: usize) -> Result<String> {
    let mut groups: [[Group; 3]; 2] = Default::default();
    let mut lines = HashSet::new();
    let mut values = HashSet::new();
    let mut history = HashMap::new();
    let mut cases = Vec::new();
    for (i, (line, _, ranking)) in rows.iter().enumerate() {
        let prefix = replay::prefix(line);
        let value = &line[prefix.len()..];
        if i < train {
            lines.insert(line);
            values.insert(value);
        } else {
            let part = usize::from(i >= validation);
            let group = if lines.contains(line) { KNOWN } else if values.contains(value) { NEW_COMBINATION } else { NEW_VALUE };
            let start = Instant::now();
            if let Some(items) = resolve(&history, ranking, prefix) {
                let replay_ns = start.elapsed().as_nanos();
                cases.push(Case { prefix, original: Outcome::new(&items, line), items, remaining: value.chars().count(),
                    part, group, replay_ns });
            } else {
                groups[part][group].excluded += 1;
            }
        }
        // Resolve digests only from preceding authorized executions, never the answer.
        history.insert(Sha256::digest(line).into(), line.as_str());
    }
    if cases.is_empty() { return Ok("insufficient comparable examples".into()); }
    let trials: Vec<_> = cases.iter().map(|c| (c.prefix, c.items.iter().map(|item| &item.line[c.prefix.len()..]).collect())).collect();
    let (known, results, settings): (Scores, Vec<Ranking>, String) =
        serde_json::from_slice(&causal_run(path, &rows[..train], Some(&trials))?)?;
    if known.is_empty() { return Ok("insufficient trainable continuations".into()); }
    if results.len() != cases.len() { return Err("incomplete offline evaluation".into()); }
    for (case, result) in cases.iter().zip(results) {
        let group = &mut groups[case.part][case.group];
        let Some((picks, times)) = result else {
            group.excluded += 1;
            continue;
        };
        let start = Instant::now();
        let lookup = causal_pick(&known, case.prefix, &case.items);
        let lookup_ns = start.elapsed().as_nanos();
        group.fallback += usize::from(lookup.is_none());
        let lookup = lookup.unwrap_or_default()[1];
        group.unreachable += usize::from(case.original.rank.is_none());
        let direct = picks.into_iter().zip(times);
        for (i, (pick, ns)) in [(0, 0), (lookup, lookup_ns)].into_iter().chain(direct).enumerate() {
            if pick >= case.items.len() { return Err("invalid offline ranking".into()); }
            group.scores[i].count([case.original, case.original.promote(pick)], case.remaining);
            group.elapsed[i] += case.replay_ns + ns;
        }
    }
    let mut report = settings;
    report.push('\n');
    for (split, parts) in ["validation", "test"].into_iter().zip(groups) {
        for (name, group) in GROUPS.into_iter().zip(parts) {
            for (i, policy) in POLICIES.iter().enumerate() {
                let score = &group.scores[i];
                let fallback = if i == KNOWN_ONLY { group.fallback } else { 0 };
                let result = if score.n == group.unreachable { "insufficient reachable examples" }
                    else if i == 0 { "reference" }
                    else if score.keys[1] < score.keys[0] || score.lost > score.gained { "regressed" }
                    else if score.keys[1] > score.keys[0] { "improved" }
                    else { "no-improvement" };
                writeln!(report, "{split} {name} {policy} n={} unreachable={} excluded={} fallback={fallback} top1={} gained={} lost={} wrong={} net_keys={} total_ns={} result={result}",
                    score.n, group.unreachable, group.excluded, score.hits[1], score.gained, score.lost,
                    score.n - score.hits[1], score.keys[1], group.elapsed[i])?;
            }
        }
    }
    Ok(report)
}
