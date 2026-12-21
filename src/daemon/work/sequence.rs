use super::*;

// The value is bound only from the current execution, never from the example.
type Step = (String, i32);
struct Route {
    project: String,
    shape: String,
    status: i32,
    via: Vec<Step>,
    target: String,
    sample: Option<String>,
}

#[derive(Default)]
pub(super) struct Sequences {
    project: String,
    recent: Vec<Step>,
    routes: VecDeque<Route>,
}

impl Sequences {
    pub fn interrupt(&mut self) {
        self.recent.clear();
    }

    pub fn forget(&mut self, project: &str) {
        if self.project == project { self.interrupt(); }
        self.routes.retain(|r| r.project != project);
    }

    pub fn advance(&mut self, db: &Store, project: &str, event: &Event, task: bool) -> Result<()> {
        if self.project != project {
            self.interrupt();
            project.clone_into(&mut self.project);
        }
        if is_ssh(&event.command) || sensitive(&event.command) || event.command.contains(crate::SHELL_OPERATORS) {
            self.interrupt();
            return Ok(());
        }
        if event.status == 0 {
            if let Some((target, arg)) = event.command.rsplit_once(' ') {
                let save = !task && db.allowed("patterns")?;
                for i in 0..self.recent.len().saturating_sub(1) {
                    let (line, status) = &self.recent[i];
                    let Some((source, value)) = shape(line) else { continue };
                    let via = &self.recent[i+1..];
                    let trigger = save.then(|| serde_json::to_string(&("sequence", &source, status, via))).transpose()?;
                    if let Some(key) = trigger.as_deref() {
                        if let Some(saved) = db.template(project, key)? {
                            if (saved.strip_suffix(" {}") == Some(target)) != (arg == value) {
                                db.invalidate_template(project, key)?;
                            }
                            continue;
                        }
                    }
                    if let Some(index) = self.routes.iter().position(|r| r.project == project && r.shape == source
                        && r.status == *status && r.via == via && r.target == target) {
                        let route = &mut self.routes[index];
                        if arg != value {
                            self.routes.remove(index);
                        } else if route.sample.as_deref().is_some_and(|s| s != value) {
                            route.sample = None;
                            if let Some(key) = trigger.as_deref() {
                                if db.save_template(project, key, "sequence", &format!("{target} {{}}"))? {
                                    self.routes.remove(index);
                                }
                            }
                        }
                    } else if arg == value && target.bytes().all(|b| b.is_ascii_alphabetic() || b" -_".contains(&b))
                        && !target.split_whitespace().any(|s| s == value) {
                        self.routes.truncate(255);
                        self.routes.push_front(Route { project: project.into(), shape: source, status: *status,
                            via: via.to_vec(), target: target.into(), sample: Some(value.into()) });
                    }
                }
            }
        }
        if self.recent.len() == 4 { self.recent.remove(0); }
        self.recent.push((event.command.clone(), event.status));
        Ok(())
    }

    pub fn suggest(&self, db: &Store, project: &str, input: &str, items: &mut Vec<Candidate>, task: bool) -> Result<()> {
        if self.project != project || self.recent.len() < 2 || !input.contains(' ') || !items.is_empty() { return Ok(()); }
        let saved = !task && db.allowed("patterns")?;
        for i in 0..self.recent.len().saturating_sub(1) {
            let (line, status) = &self.recent[i];
            let Some((source, value)) = shape(line) else { continue };
            let via = &self.recent[i+1..];
            if saved {
                let key = serde_json::to_string(&("sequence", &source, status, via))?;
                if let Some(template) = db.template(project, &key)? {
                    let line = template.replace("{}", value);
                    if line.starts_with(input) && line.len() > input.len() {
                        items.push(patterns::candidate(line, 0, "similar work · saved sequence"));
                        break;
                    }
                    continue;
                }
            }
            for r in &self.routes {
                if r.sample.is_some() || r.project != project || r.shape != source || r.status != *status { continue; }
                if task {
                    // Familiar inspections may be omitted, never skip a new operation.
                    let mut learned = r.via.iter();
                    if !via.iter().all(|step| learned.any(|known| known == step)) { continue; }
                } else if r.via != via { continue; }
                let line = format!("{} {value}", r.target);
                if line.starts_with(input) && line.len() > input.len() {
                    let why = if task { "task · learned resumption" } else { "similar work · sequence" };
                    items.push(Candidate::new(line, why.into(), 100.).sourced(Source::Personal));
                }
            }
            if !items.is_empty() { break; }
        }
        Ok(())
    }
}
