use super::*;
use preference::dpo;

enum Policy {
    Rank(Adapter),
    Causal(Scores),
    Dpo(dpo::Dpo),
}

pub(in crate::daemon) struct Active {
    pub(in crate::daemon) version: i64,
    pub(in crate::daemon) kind: String,
    policy: Policy,
}

fn base_id() -> Result<String> {
    match std::env::var_os("LMSUGGEST_BASE") {
        Some(path) => causal_id(Path::new(&path)),
        None => Ok(BASE.into()),
    }
}

impl Active {
    fn load(db: &Store, version: i64) -> Result<Self> {
        let (kind, base, weights) = db.adapter(version)?.ok_or("missing or ineligible version")?;
        Self::decode(version, kind, &base, &weights)
    }

    fn decode(version: i64, kind: String, base: &str, weights: &str) -> Result<Self> {
        let policy = if kind == preference::KIND {
            if base != dpo::BASE_ID { return Err("incompatible preference policy".into()); }
            Policy::Dpo(dpo::Dpo::load(weights)?)
        } else if base_id()? != base {
            return Err("incompatible model base".into());
        } else if base == BASE {
            Policy::Rank(Adapter::decode(weights)?)
        } else {
            let (_, _, scores): (serde_json::Value, serde_json::Value, Scores) = serde_json::from_str(weights)?;
            if scores.is_empty() { return Err("empty model".into()); }
            Policy::Causal(scores)
        };
        Ok(Self { version, kind, policy })
    }

    pub(in crate::daemon) fn apply(&self, root: &str, input: &str, choices: &mut [Candidate]) {
        let n = choices.len().min(CHOICE_LIMIT);
        let items = &mut choices[..n];
        if !comparable(input, items) { return; }
        let pick = match &self.policy {
            Policy::Rank(adapter) => Some(adapter.pick(input, items)),
            Policy::Causal(scores) => causal_pick(scores, input, items).map(|pair| pair[1]),
            Policy::Dpo(policy) => policy.live(root, input, items),
        };
        let Some(i) = pick else { return };
        for item in items.iter_mut() { item.rank.adapter = Some(self.version); }
        if i > 0 {
            items[..=i].rotate_right(1);
            let method = if self.kind == preference::KIND { "dpo" } else { "lora" };
            items[0].rank.reason.push_str(&format!(" · {method} v{}", self.version));
            items[0].rank.source = Source::Personal;
        }
    }
}

#[test]
fn only_scored_rankings_attribute_an_adapter() {
    let mut choices: Vec<_> = ["a", "b", "c"].iter().enumerate().map(|(i, arg)|
        Candidate::new(format!("echo {arg}"), "history".into(), 50. - i as f64).sourced(Source::Project)
    ).collect();
    let mut active = Active { kind: "lora".into(), version: 7, policy: Policy::Causal(Scores::new()) };
    active.apply("/", "echo ", &mut choices);
    assert!(choices.iter().all(|item| item.rank.adapter.is_none()));
    active.policy = Policy::Dpo(dpo::Dpo::default());
    active.apply("/", "echo ", &mut choices);
    assert!(choices.iter().all(|item| item.rank.adapter.is_none()));
    active.apply("/", "echo ", &mut choices[..2]);
    assert_eq!(choices[0].line, "echo a");
    assert_eq!(choices[0].rank.adapter, Some(7));
}

// The isolated ZLE probe gets one authorized held-out ranking over a private
// pipe. No pending adapter or candidate text is written to the history database.
pub(in crate::daemon) struct Trial {
    pub(in crate::daemon) root: String,
    pub(in crate::daemon) prefix: String,
    pub(in crate::daemon) choices: Vec<Candidate>,
    pub(in crate::daemon) inactive: Option<Active>,
}

impl Trial {
    pub(in crate::daemon) fn read() -> Result<Self> {
        let (kind, base, weights, root, prefix, lines, pick, scores):
            (String, String, String, String, String, Vec<String>, usize, Vec<f64>) =
            serde_json::from_reader(io::stdin().lock())?;
        if !matches!(kind.as_str(), "lora" | "preferences") || lines.len() != scores.len()
            || lines.len() > CHOICE_LIMIT || pick == 0 || pick >= lines.len() {
            return Err("invalid probe input".into());
        }
        let mut choices: Vec<_> = lines.into_iter().zip(scores).map(|(line, score)|
            Candidate::new(line, "history".into(), score).sourced(Source::Project)).collect();
        if select(&mut choices, &prefix) != 0 || !comparable(&prefix, &choices) {
            return Err("ineligible probe input".into());
        }
        let adapter = Active::decode(1, kind, &base, &weights)?;
        Ok(Self { root, prefix, choices, inactive: Some(adapter) })
    }
}

// File hashing and model decoding must not hold the interactive state lock.
pub(in crate::daemon) fn control(state: &Mutex<State>, action: &str) -> Result<String> {
    let db = Store::open(&home().join("history.sqlite3"))?;
    let slots = db.slots()?;
    if action == "list" {
        let base = base_id().unwrap_or_else(|_| "unavailable".into());
        let current = state.lock().unwrap().active.as_ref().map_or(0, |a| a.version);
        return Ok(format!("base={base} active={current} previous={}\n{}", slots.1, db.versions(&base, dpo::BASE_ID)?));
    }
    let target = match action {
        "restore" => slots.0,
        "disable" => 0,
        "rollback" => slots.1,
        id => {
            let id = id.parse::<i64>()?;
            if id <= 0 { return Err("expected positive version".into()); }
            id
        }
    };
    let active = if target != 0 { Some(Active::load(&db, target)?) } else { None };
    let mut guard = state.lock().unwrap();
    if guard.store.slots()? != slots || (target != 0 && !guard.store.available(target)?) {
        return Err("version changed during switch".into());
    }
    if target != slots.0 { guard.store.activate(target)?; }
    if action == "restore" && guard.active.is_some() { return Ok(String::new()); }
    for s in guard.sessions.values_mut() { s.cancel(); }
    guard.active = active;
    Ok(format!("active={target}\n"))
}
