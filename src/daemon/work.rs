use super::*;

#[derive(Default)]
pub(super) struct Workflows {
    pub mode: String,
    examples: VecDeque<Example>,
}

struct Example {
    project: String,
    shape: String,
    status: i32,
    target: String,
    sample: String,
}

// Only simple final arguments are entities. The literal prefix fixes the
// operation and the final slash separates a branch family from its name.
fn shape(line: &str) -> Option<(String, &str)> {
    let (op, arg) = line.rsplit_once(' ')?;
    if !line.bytes().all(|b| b.is_ascii_alphanumeric() || b" -_./".contains(&b)) || is_ssh(line) {
        return None;
    }
    let value = arg.rsplit('/').next()?;
    if value.is_empty() || value.starts_with(['.', '-']) { return None; }
    let kind = if value.bytes().all(|b| b.is_ascii_digit()) { "id" }
        else if let Some((_, ext)) = value.rsplit_once('.') { ext } else { "name" };
    Some((format!("{op} {}:{kind}", &arg[..arg.len()-value.len()]), value))
}

impl Workflows {
    pub fn observe(&mut self, project: &str, source: &Event, next: &str) {
        if self.mode != "structure" { return; }
        let Some((shape, value)) = shape(&source.command) else { return };
        let Some((target, arg)) = next.rsplit_once(' ') else { return };
        if arg != value || target.contains(crate::SHELL_OPERATORS) || is_ssh(next) { return; }
        self.examples.truncate(255);
        self.examples.push_front(Example { project: project.into(), shape, status: source.status,
            target: target.into(), sample: value.into() });
    }

    pub(super) fn suggest(&self, project: &str, source: &Event, input: &str, items: &mut Vec<Candidate>) {
        if self.mode != "structure" { return; }
        let Some((shape, value)) = shape(&source.command) else { return };
        let mut seen = HashMap::new();
        for ex in &self.examples {
            if ex.project != project || ex.status != source.status || ex.shape != shape { continue; }
            if input.rsplit_once(' ').map(|(head, _)| head) != Some(ex.target.as_str()) { continue; }
            let first = seen.entry(&ex.target).or_insert(&ex.sample);
            if **first == ex.sample { continue; }
            let line = format!("{} {value}", ex.target);
            if line.len() > input.len() && line.starts_with(input) {
                items.push(Candidate::new(line, "similar work · same project structure".into(), 98.).sourced(Source::Personal));
            }
        }
    }
}

impl Fast<'_> {
    pub(super) fn enhanced(&self, ctx: &Context<'_>, patterns: &Patterns, work: &Workflows) -> Result<(Vec<Candidate>, usize, bool)> {
        self.rank_with(ctx, Some(patterns), None, Some(work))
    }
}
