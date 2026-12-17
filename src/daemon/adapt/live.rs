use super::*;
use preference::dpo;

enum Policy {
    Rank(Adapter),
    Causal(Scores),
    Dpo(dpo::Dpo),
}

pub(in crate::daemon) struct Active {
    version: i64,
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
        let policy = if kind == preference::KIND {
            if base != dpo::BASE_ID { return Err("incompatible preference policy".into()); }
            Policy::Dpo(dpo::Dpo::load(&weights)?)
        } else if base_id()? != base {
            return Err("incompatible model base".into());
        } else if base == BASE {
            let (a, b): (Factors, Factors) = serde_json::from_str(&weights)?;
            if a.len() != WIDTH || b.len() != WIDTH { return Err("invalid adapter dimensions".into()); }
            Policy::Rank(Adapter { a, b })
        } else {
            let (_, _, scores): (serde_json::Value, serde_json::Value, Scores) = serde_json::from_str(&weights)?;
            if scores.is_empty() { return Err("empty model".into()); }
            Policy::Causal(scores)
        };
        Ok(Self { version, kind, policy })
    }

    pub(in crate::daemon) fn apply(&self, root: &str, input: &str, choices: &mut [Candidate]) {
        let n = choices.len().min(CHOICE_LIMIT);
        let items = &mut choices[..n];
        if input.is_empty() || items.len() < 2 || items.iter().any(|c| !matches!(c.rank.source, Source::History | Source::Project)
            || replay::prefix(&c.line) != input || is_ssh(&c.line)) { return; }
        let i = match &self.policy {
            Policy::Rank(adapter) => adapter.pick(input, items),
            Policy::Causal(scores) => causal_pick(scores, input, items)[1],
            Policy::Dpo(policy) => policy.live(root, input, items),
        };
        if i > 0 {
            items[..=i].rotate_right(1);
            let method = if self.kind == preference::KIND { "dpo" } else { "lora" };
            items[0].rank.reason.push_str(&format!(" · {method} v{}", self.version));
            items[0].rank.source = Source::Personal;
        }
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
