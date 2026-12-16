use super::*;

const MONTH: u64 = 30 * 86400;

// A missing sample denotes an exact correction. Otherwise copy only the last
// path component, keeping both command stems and the directory fixed.
struct Rule {
    project: String,
    from: String,
    to: String,
    sample: Option<String>,
    stamp: u64,
    validated: bool,
}

#[derive(Default)]
pub(super) struct Patterns(VecDeque<Rule>);

fn simple(line: &str) -> bool {
    !sensitive(line) && line.bytes().all(|b| b.is_ascii_alphanumeric() || b" -_./".contains(&b))
}

fn component(value: &str) -> bool {
    !value.is_empty() && !value.starts_with(['-', '.']) && !value.contains([' ', '/']) && simple(value)
}

fn correction(old: &str, new: &str) -> bool {
    if !simple(old) || !simple(new) || old == new { return false; }
    let option = new.strip_prefix(old).and_then(|s| s.strip_prefix(" --"));
    if option.is_some_and(|s| component(s) && !s.contains('.')) { return true; }
    let mut before = old.split(' ');
    let mut after = new.split(' ');
    before.next() != after.next() && before.eq(after)
}

pub(super) fn candidate(line: String, age: u64, reason: &str) -> Candidate {
    Candidate::new(line, reason.into(), 95. / (1. + age as f64 / MONTH as f64)).sourced(Source::Personal)
}

impl Patterns {
    pub(super) fn observe(&mut self, project: &str, previous: Option<&str>, original: Option<&str>,
                          line: &str, stamp: u64, improves: impl FnOnce(&Self, &str) -> Result<bool>) -> Result<()> {
        self.0.retain(|r| stamp.saturating_sub(r.stamp) < MONTH &&
            !(r.project == project && r.sample.is_none() && (r.from == line ||
                (Some(r.from.as_str()) == original && r.to != line))));
        let (from, to, sample) = if let Some(old) = original {
            if !correction(old, line) || !permitted(&line[..1], &Candidate::new(line.into(), "personal pattern".into(), 1.)) {
                return Ok(());
            }
            (old, line, None)
        } else {
            let Some(prev) = previous.filter(|s| simple(s)) else { return Ok(()) };
            let Some((stem, arg)) = prev.rsplit_once(' ') else { return Ok(()) };
            let Some((dir, value)) = arg.rsplit_once('/') else { return Ok(()) };
            let Some((target, actual)) = line.rsplit_once(' ') else { return Ok(()) };
            if dir.is_empty() || stem.is_empty() || !component(value) || !simple(target) { return Ok(()); }
            let from = &prev[..prev.len() - value.len()];
            let to = &line[..line.len() - actual.len()];
            if actual != value {
                self.0.retain(|r| r.project != project || r.from != from || r.to != to);
                return Ok(());
            }
            (from, to, Some(value))
        };
        if let Some(index) = self.0.iter().position(|r| r.project == project && r.from == from && r.to == to) {
            let rule = &self.0[index];
            if sample.is_some() && rule.sample.as_deref() == sample { return Ok(()); }
            // Revalidate against all other active rules, never against itself.
            let active = std::mem::take(&mut self.0[index].validated);
            let result = improves(self, to);
            let rule = &mut self.0[index];
            rule.validated = active;
            if result? {
                rule.validated = true;
                rule.stamp = stamp;
            }
        } else {
            self.0.truncate(255);
            self.0.push_front(Rule { project: project.into(), from: from.into(), to: to.into(),
                sample: sample.map(str::to_owned), stamp, validated: false });
        }
        Ok(())
    }

    pub(super) fn suggest(&self, project: &str, previous: Option<&str>, input: &str, stamp: u64, out: &mut Vec<Candidate>) {
        for r in &self.0 {
            let age = stamp.saturating_sub(r.stamp);
            if !r.validated || r.project != project || age >= MONTH { continue; }
            let line = if r.sample.is_some() {
                let Some(value) = previous.and_then(|s| s.strip_prefix(&r.from)).filter(|s| component(s)) else { continue };
                if !input.starts_with(&r.to) && !r.to.starts_with(input) { continue; }
                format!("{}{value}", r.to)
            } else {
                if input.is_empty() || !r.to.starts_with(input) { continue; }
                r.to.clone()
            };
            if line.len() > input.len() && line.starts_with(input) {
                let reason = if r.sample.is_some() {
                    "personal pattern · this session · 1 command ago".into()
                } else {
                    format!("personal pattern · project correction · {} days ago", age / 86400)
                };
                out.push(candidate(line, age, &reason));
            }
        }
    }

    pub(super) fn list(&self, project: &str, stamp: u64, mut out: &UnixStream) -> io::Result<()> {
        for r in &self.0 {
            if r.project != project || stamp.saturating_sub(r.stamp) >= MONTH { continue; }
            let slot = if r.sample.is_some() { "<value>" } else { "" };
            let state = if r.validated { "active" } else { "pending" };
            writeln!(out, "{state}\t{}{slot} -> {}{slot}", r.from, r.to)?;
        }
        Ok(())
    }

    pub(super) fn forget(&mut self, project: &str) {
        self.0.retain(|r| r.project != project);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrections_require_repetition_and_expire() {
        let mut patterns = Patterns::default();
        for (old, new) in [("git log", "git log --oneline"), ("grep foo", "rg foo")] {
            for expected in [false, true] {
                patterns.observe("p", None, Some(old), new, 1, |_, _| Ok(true)).unwrap();
                let mut choices = vec![];
                patterns.suggest("p", None, &new[..1], 2, &mut choices);
                assert_eq!(choices.iter().any(|c| c.line == new), expected);
            }
        }
        for (project, time) in [("other", 2), ("p", MONTH + 1)] {
            let mut choices = vec![];
            patterns.suggest(project, None, "git ", time, &mut choices);
            assert!(choices.is_empty());
        }
        for (old, new) in [("git push", "git push --force"), ("git log", "git log --token")] {
            patterns.observe("p", None, Some(old), new, 2, |_, _| unreachable!()).unwrap();
        }
        patterns.observe("p", None, None, "git log", 3, |_, _| unreachable!()).unwrap();
        let mut choices = vec![];
        patterns.suggest("p", None, "git ", 4, &mut choices);
        assert!(choices.is_empty());
    }

    #[test]
    fn repeated_values_and_baseline_hits_do_not_validate() {
        let mut patterns = Patterns::default();
        for (arg, hit) in [("a", false), ("a", false), ("b", true), ("c", false)] {
            patterns.observe("p", Some(&format!("switch feature/{arg}")), None,
                &format!("test {arg}"), 1, |_, _| Ok(!hit)).unwrap();
            let mut choices = vec![];
            patterns.suggest("p", Some("switch feature/next"), "test ", 2, &mut choices);
            assert_eq!(choices.first().map(|c| c.line.as_str()), (arg == "c").then_some("test next"));
        }
    }
}
