use super::*;
mod sequence;

#[derive(Default)]
pub(super) struct Workflows {
    pub mode: String,
    pub rules: transform::Rules,
    sequences: sequence::Sequences,
    pub skip_pair: bool,
    skip_running: bool,
    staged: Option<(String, u8)>,
    examples: VecDeque<Example>,
    pub search_ns: Option<std::cell::Cell<u128>>,
}

type Vectors = HashMap<String, Vec<f32>>;

fn load_vectors() -> Option<Vectors> {
    let path = std::env::var_os("LMSUGGEST_VECTORS")?;
    use std::os::unix::fs::OpenOptionsExt;
    let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?;
    if !file.metadata().ok()?.is_file() || file.metadata().ok()?.len() > 16 * 1024 * 1024 { return None; }
    let mut vectors = Vectors::new();
    let mut width = None;
    for row in BufReader::new(file).lines() {
        let row = row.ok()?;
        let mut fields = row.split_whitespace();
        let word = fields.next()?;
        let mut v = fields.map(str::parse::<f32>).collect::<std::result::Result<Vec<_>, _>>().ok()?;
        let norm = v.iter().map(|x| x*x).sum::<f32>().sqrt();
        if !norm.is_finite() || norm == 0. || *width.get_or_insert(v.len()) != v.len() { return None; }
        for x in &mut v { *x /= norm; }
        vectors.insert(word.into(), v);
    }
    (!vectors.is_empty()).then_some(vectors)
}

static VECTORS: LazyLock<Option<Vectors>> = LazyLock::new(load_vectors);

pub(super) fn preload() {
    LazyLock::force(&VECTORS);
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).map(|(x,y)| x*y).sum::<f32>() >= 0.9
}

// None means no usable vector, not a negative match.
fn similar(a: &str, b: &str) -> Option<bool> {
    let vectors = VECTORS.as_ref()?;
    let (a, sa) = a.rsplit_once(' ')?;
    let (b, sb) = b.rsplit_once(' ')?;
    let (ta, a) = a.rsplit_once(' ')?;
    let (tb, b) = b.rsplit_once(' ')?;
    if ta != tb || sa != sb { return Some(false); }
    let (va, vb) = (vectors.get(a)?, vectors.get(b)?);
    Some(close(va, vb))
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

fn incidental(command: &str) -> bool {
    matches!(command, "pwd" | "date" | "whoami")
}

impl Workflows {
    pub fn supported(mode: &str) -> bool {
        matches!(mode, "structure" | "embedding" | "sequence" | "both" | "task" | "rules")
    }

    pub fn stats_mode(&self, method: &str) -> String {
        // Both values cross the shell protocol. Only persist fixed labels.
        match self.mode.as_str() {
            "" => "disabled".into(),
            "sequence" | "embedding" | "both" => match method {
                "structure" | "embedding" | "both" | "fallback" | "unused" => format!("{}:{method}", self.mode),
                _ => "unknown".into(),
            },
            "structure" | "task" | "rules" => self.mode.clone(),
            _ => "unknown".into(),
        }
    }

    pub fn uses_sequences(&self) -> bool {
        matches!(self.mode.as_str(), "structure" | "embedding" | "sequence" | "both" | "task")
    }

    pub fn consent_changed(&mut self, running: bool) {
        if self.mode == "task" { return; }
        self.rules.cancel();
        self.rules = Default::default();
        self.sequences = Default::default();
        self.skip_pair = true;
        self.skip_running = running;
    }

    pub fn reset(&mut self) {
        self.rules.cancel();
        *self = Self { mode: std::mem::take(&mut self.mode), ..Self::default() };
    }

    pub fn forget(&mut self, project: &str) {
        self.rules.forget(project);
        self.sequences.forget(project);
        self.examples.retain(|e| e.project != project);
        if self.staged.as_ref().is_some_and(|(root, _)| root == project) { self.staged = None; }
    }

    pub fn interrupt(&mut self) {
        self.staged = None;
        self.sequences.interrupt();
        self.rules.cancel();
    }

    pub fn advance<'a>(&mut self, db: &Store, project: &str, event: &Event, typed: bool, prior: impl Iterator<Item = &'a Event>) -> Result<()> {
        let task = self.mode == "task";
        self.skip_pair = std::mem::take(&mut self.skip_running);
        if !typed || self.skip_pair || (task && event.status != 0) {
            self.interrupt();
            return Ok(());
        }
        if self.uses_sequences() {
            self.sequences.advance(db, project, event, &self.mode, prior)?;
        }
        if !task { return Ok(()); }
        self.staged = match event.command.as_str() {
            cmd if incidental(cmd) => self.staged.take()
                .filter(|(root, n)| root == project && *n < 2).map(|(root, n)| (root, n+1)),
            cmd if cmd.starts_with("git add ") && !cmd.contains(crate::SHELL_OPERATORS)
                && shlex::split(&cmd[8..]).is_some_and(|args| {
                    args.iter().all(|s| !s.starts_with('-') || matches!(s.as_str(), "--" | "-A" | "-u" | "--all" | "--update"))
                        && args.iter().any(|s| !s.is_empty() && s != "--")
                }) => Some((project.into(), 0)),
            _ => None,
        };
        Ok(())
    }

    pub fn observe(&mut self, project: &str, source: &Event, next: &str) {
        if !Self::supported(&self.mode) { return; }
        if matches!(self.mode.as_str(), "task" | "rules") { return; }
        let Some((shape, value)) = shape(&source.command) else { return };
        let Some((target, arg)) = next.rsplit_once(' ') else { return };
        if arg != value || target.contains(crate::SHELL_OPERATORS) || is_ssh(next) { return; }
        self.examples.truncate(255);
        self.examples.push_front(Example { project: project.into(), shape, status: source.status,
            target: target.into(), sample: value.into() });
    }

    pub(super) fn suggest(&self, db: &Store, project: &str, source: &Event, ctx: &Context<'_>, items: &mut Vec<Candidate>) -> Result<bool> {
        let start = self.search_ns.as_ref().map(|_| Instant::now());
        let result = self.retrieve(db, project, source, ctx, items);
        if let (Some(total), Some(start)) = (&self.search_ns, start) {
            total.set(total.get() + start.elapsed().as_nanos());
        }
        result
    }

    pub fn memory(&self) -> (usize, usize) {
        let index = self.sequences.index_bytes() + self.examples.capacity() * size_of::<Example>()
            + self.examples.iter().map(|e| e.project.capacity() + e.shape.capacity() + e.target.capacity() + e.sample.capacity()).sum::<usize>();
        let vectors = if self.mode == "structure" { 0 } else {
            VECTORS.as_ref().map_or(0, |v| v.capacity() * size_of::<(String, Vec<f32>)>()
                + v.iter().map(|(key, values)| key.capacity() + values.capacity() * size_of::<f32>()).sum::<usize>())
        };
        (index, vectors)
    }

    fn retrieve(&self, db: &Store, project: &str, source: &Event, ctx: &Context<'_>, items: &mut Vec<Candidate>) -> Result<bool> {
        if !Self::supported(&self.mode) { return Ok(false); }
        let input = ctx.input;
        if self.mode == "rules" {
            if source.status == 0 && !self.skip_pair { self.rules.suggest(db, project, source, input, items)?; }
            return Ok(false);
        }
        let task = self.mode == "task";
        if self.sequences.suggest(db, project, ctx, items, &self.mode)? { return Ok(true); }
        if task {
            if self.staged.as_ref().is_some_and(|(root, n)| root == project && *n > 0)
                && input.starts_with("git ") && "git commit".starts_with(input) && input != "git commit"
                && items.is_empty()
            {
                items.push(Candidate::new("git commit".into(), "task · resume commit preparation".into(), 78.).sourced(Source::Personal));
            }
            return Ok(false);
        }
        let Some((shape, value)) = shape(&source.command) else { return Ok(false) };
        let Some((head, _)) = input.rsplit_once(' ') else { return Ok(false) };
        let mut first = None;
        let mut semantic = false;
        let mut structural = false;
        for ex in &self.examples {
            if ex.project != project || ex.status != source.status || head != ex.target { continue; }
            let exact = ex.shape == shape;
            let similarity = if matches!(self.mode.as_str(), "embedding" | "both") { similar(&shape, &ex.shape) } else { None };
            let use_shape = exact && (self.mode != "embedding" || similarity.is_none());
            if !use_shape && similarity != Some(true) { continue; }
            semantic |= similarity == Some(true);
            structural |= use_shape;
            if first.is_none() { first = Some(&ex.sample); continue; }
            if first == Some(&ex.sample) { continue; }
            let line = format!("{head} {value}");
            if line.len() > input.len() && line.starts_with(input) {
                let (method, retrieval, score) = match (structural, semantic) {
                    (true, true) if self.mode == "both" => ("structure + embedding", "both", 99.),
                    (_, true) => ("embedding", "embedding", 96.),
                    _ if matches!(self.mode.as_str(), "embedding" | "both") => ("structure", "fallback", 98.),
                    _ => ("structure", "structure", 98.),
                };
                let mut candidate = Candidate::new(line, format!("similar work · {method}"), score).sourced(Source::Personal);
                candidate.rank.retrieval = retrieval;
                items.push(candidate);
            }
            break;
        }
        Ok(false)
    }
}

impl Fast<'_> {
    pub(super) fn prior_work(&self, ctx: &Context<'_>, patterns: &Patterns, work: &mut Workflows) -> Result<Vec<Candidate>> {
        let sequences = std::mem::take(&mut work.sequences);
        let timer = work.search_ns.take();
        let result = self.enhanced(ctx, patterns, work);
        work.search_ns = timer;
        work.sequences = sequences;
        Ok(result?.0)
    }

    pub(super) fn enhanced(&self, ctx: &Context<'_>, patterns: &Patterns, work: &Workflows) -> Result<(Vec<Candidate>, usize, bool)> {
        self.rank_with(ctx, Some(patterns), None, Some(work))
    }
}
