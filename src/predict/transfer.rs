use super::{unsafe_path_operators, Candidate, PathPrefix};
use std::collections::VecDeque;

struct Pair {
    project: String,
    from: Vec<String>,
    to: Vec<String>,
}

// Bound evidence like the daemon's recent context. Never store a second history on disk.
#[derive(Default)]
pub struct Transfers(VecDeque<Pair>);

fn words(line: &str) -> Option<Vec<String>> {
    if unsafe_path_operators(line) || line.contains(['*', '?', '[', '{', '}', '~', '(', ')', '^']) {
        return None;
    }
    shlex::split(line).filter(|words| words.len() >= 2 && !words.iter().any(|w| w.starts_with('=')))
}

impl Transfers {
    pub fn observe(&mut self, project: &str, previous: &str, line: &str) {
        let (Some(from), Some(to)) = (words(previous), words(line)) else {
            return;
        };
        self.0.truncate(255);
        self.0.push_front(Pair { project: project.into(), from, to });
    }

    pub fn suggest(&self, project: &str, previous: &str, input: &str) -> Option<Candidate> {
        if self.0.is_empty() || unsafe_path_operators(input) { return None; }
        let (prefix, target) = super::argument_head(input)?;
        if target.is_empty() || super::columns::runs_code(&target) { return None; }
        let path = PathPrefix::parse(&input[prefix.len()+1..])?;
        let source = words(previous)?;
        let mut learned = None;
        for i in 1..source.len() {
            let value = &source[i];
            if value.is_empty() || value.starts_with('-') {
                continue;
            }
            let mut first = None;
            let mut distinct = false;
            for pair in &self.0 {
                if pair.project != project || pair.from.len() != source.len()
                    || pair.from[..i] != source[..i] || pair.from[i+1..] != source[i+1..]
                    || !pair.to.starts_with(&target) || pair.to.len() <= target.len()
                {
                    continue;
                }
                let arg = &pair.from[i];
                if arg != &pair.to[target.len()] || arg.is_empty() || arg.starts_with('-') {
                    distinct = false;
                    break;
                }
                distinct |= first.is_some_and(|old| old != arg);
                first = Some(arg);
            }
            if distinct && learned.replace(value).is_some() {
                return None; // More than one possible source slot.
            }
        }
        let line = format!("{prefix} {}", path.complete(learned?)?);
        (line.len() > input.len() && line.starts_with(input)).then(|| {
            Candidate::new(line, "argument reuse · this session · 1 command ago".into(), 100.).sourced(crate::store::Source::Transfer)
        })
    }
}

#[test]
fn requires_consistent_distinct_examples_in_one_project() {
    let mut rules = Transfers::default();
    let predict = |r: &Transfers| r.suggest("p", "edit --file 'new name'", "run test ");
    rules.observe("p", "edit --file a", "run test a");
    rules.observe("p", "edit --file a", "run test a");
    rules.observe("q", "edit --file b", "run test b");
    assert!(predict(&rules).is_none());
    rules.observe("p", "edit --file 'b c'", "run test 'b c'");
    assert_eq!(predict(&rules).unwrap().line, "run test 'new name'");
    assert!(rules.suggest("p", "edit --file new", "run test x").is_none());
    assert!(rules.suggest("p", "edit --file --force", "run test ").is_none());
    assert_eq!(rules.suggest("p", "edit --file ' chapter #1.py'", "run test ' ").unwrap().line,
        "run test ' chapter #1.py'");
    assert_eq!(rules.suggest("p", "edit --file 'my\"file.py'", "run test \"my\\").unwrap().line,
        "run test \"my\\\"file.py\"");
    rules.observe("p", "edit --file d", "run test unrelated --mode=fast");
    assert!(predict(&rules).is_none());
}
