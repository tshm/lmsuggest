use super::*;

const DEPTH: usize = 4;

enum Evidence {
    Pending(String),
    Confirmed,
}

struct Route {
    project: String,
    key: String,
    template: String,
    evidence: Evidence,
}

#[derive(Default)]
pub(super) struct Sequences {
    project: String,
    depth: usize,
    routes: VecDeque<Route>,
    persist: bool,
}

// Newest first. The command supplying the value need not start the sequence.
// Check longer contexts before their suffixes, including earlier successes/failures.
fn bindings<'a>(events: &'a [&'a Event], task: bool) -> impl Iterator<Item = (String, &'a str, usize)> + 'a {
    (2..=events.len()).rev().flat_map(move |width| {
        (1..width).filter_map(move |index| {
            if task && index + 1 != width { return None; }
            let (source, value) = shape(&events[index].command)?;
            let steps: Vec<_> = events[..width].iter().enumerate().filter_map(|(i, e)| {
                if i == index { return Some((source.as_str(), e.status)); }
                // Only known read-only checks may disappear. In particular a switch
                // away and a switch back are not two independent optional steps.
                if task && incidental(&e.command) { return None; }
                Some((e.command.as_str(), e.status))
            }).collect();
            let key = serde_json::json!(["sequence", steps]).to_string();
            Some((key, value, index + 1))
        })
    })
}

fn column_key(events: &[&Event], head: &str) -> String {
    let steps: Vec<_> = events.iter().map(|e| (&e.command, e.status)).collect();
    serde_json::json!(["column", steps, head]).to_string()
}

// Only a command and optional verb can be supplied implicitly. Never freeze a
// flag argument or a token from a listing into the fixed part of a template.
fn operation(head: &str, events: &[&Event]) -> bool {
    let mut words = head.split(' ');
    let valid = |word: &str| word.starts_with(char::is_alphabetic)
        && word.bytes().all(|b| b.is_ascii_alphabetic() || b"-_".contains(&b))
        && events.iter().all(|e| !e.output.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_').any(|w| w == word));
    valid(words.next().unwrap()) && words.next().is_none_or(valid) && words.next().is_none()
}

impl Sequences {
    pub fn interrupt(&mut self) { self.depth = 0; }

    pub fn forget(&mut self, project: &str) {
        if self.project == project { self.interrupt(); }
        self.routes.retain(|r| r.project != project);
    }

    fn find(&self, db: &Store, key: &str) -> Result<Option<(String, bool)>> {
        if self.persist {
            if let Some(template) = db.template(&self.project, key)? { return Ok(Some((template, true))); }
        }
        Ok(self.routes.iter().find(|r| r.project == self.project && r.key == key && matches!(r.evidence, Evidence::Confirmed))
            .map(|r| (r.template.clone(), false)))
    }

    fn learn(&mut self, db: &Store, key: String, kind: &str, template: Option<&str>, value: &str) -> Result<()> {
        let index = self.routes.iter().position(|r| r.project == self.project && r.key == key);
        if self.persist {
            if let Some(saved) = db.template(&self.project, &key)? {
                if Some(saved.as_str()) != template { db.invalidate_template(&self.project, &key)?; }
                if let Some(i) = index { self.routes.remove(i); }
                return Ok(());
            }
        }
        if let Some(i) = index {
            let route = &mut self.routes[i];
            if Some(route.template.as_str()) != template {
                self.routes.remove(i);
            } else if matches!(&route.evidence, Evidence::Pending(first) if first != value) {
                if self.persist && db.save_template(&self.project, &key, kind, &route.template)? {
                    self.routes.remove(i);
                } else {
                    route.evidence = Evidence::Confirmed;
                }
            }
        } else if let Some(template) = template {
            self.routes.truncate(255);
            self.routes.push_front(Route { project: self.project.clone(), key, template: template.into(), evidence: Evidence::Pending(value.into()) });
        }
        Ok(())
    }

    pub fn advance<'a>(&mut self, db: &Store, project: &str, event: &Event, task: bool, prior: impl Iterator<Item = &'a Event>) -> Result<()> {
        if self.project != project {
            self.interrupt();
            project.clone_into(&mut self.project);
        }
        if is_ssh(&event.command) || sensitive(&event.command) || event.command.contains(crate::SHELL_OPERATORS) {
            self.interrupt();
            return Ok(());
        }
        self.persist = !task && db.allowed("patterns")?;
        if self.depth >= 2 && event.status == 0 {
            if let Some((head, arg)) = event.command.rsplit_once(' ') {
                let events: Vec<_> = prior.take(self.depth).collect();
                // All suffixes share the same evidence, including output before the binding.
                let template = (operation(head, &events) && !head.split_whitespace().any(|s| s == arg))
                    .then(|| format!("{head} {{}}"));
                for (key, value, _) in bindings(&events, task) {
                    self.learn(db, key, "sequence", template.as_deref().filter(|_| arg == value), value)?;
                }
                for width in 2..=events.len() {
                    let source = events[width-1];
                    if source.cwd != event.cwd || source.output.is_empty() { continue; }
                    let field = predict::columns::sequence_field(source, head, arg);
                    self.learn(db, column_key(&events[..width], head), "column", field.as_deref(), arg)?;
                }
            }
        }
        self.depth = (self.depth + 1).min(DEPTH);
        Ok(())
    }

    pub fn suggest(&self, db: &Store, project: &str, ctx: &Context<'_>, items: &mut Vec<Candidate>, task: bool) -> Result<bool> {
        let input = ctx.input;
        if self.project != project || self.depth < 2 || (self.routes.is_empty() && !self.persist) { return Ok(false); }
        let Some((head, _)) = input.rsplit_once(' ') else { return Ok(false) };
        let events: Vec<_> = ctx.recent.iter().take(self.depth).take_while(|e| e.same_session).collect();
        for width in (2..=events.len()).rev() {
            let source = events[width-1];
            if ctx.cwd.is_some_and(|cwd| source.cwd != cwd) { continue; }
            if let Some((field, saved)) = self.find(db, &column_key(&events[..width], head))? {
                // As with an immediate learned column, a missing cell suppresses
                // stale history, other shells' output and the model.
                items.clear();
                for value in predict::columns::sequence_values(source, head, &field) {
                    Self::offer(items, input, format!("{head} {value}"), width, task, saved, "output column");
                }
                return Ok(true);
            }
        }
        if items.iter().any(|c| !c.rank.reason.contains(" · same project · ")) { return Ok(false); }
        for (key, value, distance) in bindings(&events, task) {
            if let Some((template, saved)) = self.find(db, &key)? {
                Self::offer(items, input, template.replace("{}", value), distance, task, saved, "sequence");
                break;
            }
        }
        Ok(false)
    }

    fn offer(items: &mut Vec<Candidate>, input: &str, line: String, distance: usize, task: bool, saved: bool, kind: &str) {
        if !line.starts_with(input) || line.len() <= input.len() { return; }
        let method = if task { "task · learned resumption" } else { "similar work" };
        let stored = if saved { "saved " } else { "" };
        let reason = format!("{method} · {stored}{kind} · this session · {distance} commands ago");
        items.push(Candidate::new(line, reason, 100.).sourced(Source::Personal));
    }
}
