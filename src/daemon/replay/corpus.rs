use super::*;
mod student;
mod workflows;
use student::Student;

#[derive(Clone, Copy, PartialEq)]
enum Corpus { CopyV1, WorkflowsV2 }

impl Corpus {
    fn teach(self, row: &Example) -> String {
        match self {
            Self::CopyV1 => row.teach(),
            Self::WorkflowsV2 => workflows::teach(row),
        }
    }

    fn teacher(self) -> &'static str {
        match self {
            Self::CopyV1 => "local-transducer-v1",
            Self::WorkflowsV2 => "local-transducer-v2",
        }
    }

    fn format(self) -> &'static str {
        match self {
            Self::CopyV1 => "copy-v1-int8",
            Self::WorkflowsV2 => "workflow-v2-int8",
        }
    }
}

// Split, producer, prefix, completion value, selection value, missing value.
const FLOWS: [(&str, &str, &str, &str, &str, &str); 6] = [
    ("train", "pods list", "pods logs ", "amber", "ochre", "plum"),
    ("train", "tasks queue", "tasks show ", "elm", "oak", "pine"),
    ("train", "bundles scan", "bundles inspect ", "east", "west", "north"),
    ("validation", "runs recent", "runs trace ", "linen", "silk", "wool"),
    ("test", "builds failed", "builds explain ", "tulip", "lily", "rose"),
    ("test", "nodes discover", "nodes describe ", "cobalt", "silver", "gold"),
];

struct Example {
    split: &'static str,
    task: &'static str,
    previous: Event,
    prefix: &'static str,
    choices: Vec<Candidate>,
    answer: String,
}

impl Example {
    fn context(&self) -> Context<'_> {
        Context { input: self.prefix, cwd: None, recent: std::slice::from_ref(&self.previous), aliases: "", commands: "" }
    }

    fn teach(&self) -> String {
        // Local two-state copy transducer: only copy after a `current` marker.
        for row in self.previous.output.lines() {
            if let Some(value) = row.strip_prefix("current ") {
                let line = format!("{}{value}", self.prefix);
                if self.choices.is_empty() || self.choices.iter().any(|c| c.line == line) { return line; }
            }
        }
        String::new()
    }

    fn verified(&self, reply: &str) -> bool {
        reply == self.answer && (reply.is_empty() || permitted(self.prefix, &llm(reply.into())))
            && self.choices.iter().all(|c| permitted(self.prefix, c))
    }

    fn infer(&self, conn: &mut BufReader<UnixStream>) -> Result<Option<String>> {
        if self.choices.is_empty() {
            let reply = llm(generate(conn, &self.context(), &[])?);
            return Ok(model_allowed(self.prefix, &reply).then_some(reply.line));
        }
        match choose(conn, &self.context(), &self.choices)? {
            Decision::Pick(i) => Ok(Some(self.choices[i].line.clone())),
            Decision::Abstain => Ok(Some(String::new())),
            Decision::Invalid => Ok(None),
            Decision::Failed => Err("selection transport failed".into()),
        }
    }
}

fn examples() -> Vec<Example> {
    let mut rows = Vec::new();
    for (i, (split, cmd, prefix, a, b, c)) in FLOWS.into_iter().enumerate() {
        for (task, value, expected) in [("complete", a, a), ("select", b, b), ("abstain", c, "")] {
            let other = if value == a { b } else { a };
            let output = if i % 2 == 0 { format!("old {other}\ncurrent {value}") } else { format!("current {value}\nold {other}") };
            let previous = Event { command: cmd.into(), output, status: 0, cwd: String::new(), incomplete: false, age: 0, same_session: true, distance: 1 };
            let mut choices = vec![];
            if task != "complete" {
                let pair = if i % 2 == 0 { [a, b] } else { [b, a] };
                for word in pair { choices.push(Candidate::new(format!("{prefix}{word}"), "history".into(), 2.0 - choices.len() as f64)); }
            }
            let answer = if expected.is_empty() { String::new() } else { format!("{prefix}{expected}") };
            rows.push(Example { split, task, previous, prefix, choices, answer });
        }
    }
    rows
}

#[derive(Default)]
struct Metrics {
    score: Score,
    first: u128,
    warm: u128,
}

impl Metrics {
    fn record(&mut self, row: &Example, reply: &str, baseline: &str, ns: u128) {
        let s = &mut self.score;
        if s.cases == 0 { self.first = ns; } else { self.warm += ns; }
        let hit = reply == row.answer;
        s.cases += 1;
        s.shown += usize::from(!reply.is_empty());
        s.abstained += usize::from(reply.is_empty());
        s.top1 += usize::from(hit);
        s.wrong += usize::from(!hit && !reply.is_empty());
        s.gained += usize::from(hit && baseline != row.answer);
        s.lost += usize::from(!hit && baseline == row.answer);
        if hit && !reply.is_empty() {
            s.saved += Outcome::at(0).saved_keys(reply[row.prefix.len()..].chars().count());
        }
    }
    fn print(&self, name: &str, task: &str) {
        let s = &self.score;
        if s.cases == 0 { println!("{name} task={task} NA"); return; }
        let warm = self.warm.checked_div((s.cases - 1) as u128).map_or("NA".into(), |n| n.to_string());
        println!("{name} task={task} n={} correct={} shown={} wrong={} net_keys={} abstain={} invalid={} gained={} lost={} first_ns={} subsequent_mean_ns={warm}",
            s.cases, s.top1, s.shown, s.wrong, s.saved, s.abstained, s.invalid, s.gained, s.lost, self.first);
    }
}

pub(super) fn run(args: &[String]) -> Result<()> {
    let v2 = args.first().is_some_and(|a| a == "v2");
    let args = &args[usize::from(v2)..];
    let llm = args.first().is_some_and(|a| a == "--llm");
    let args = &args[usize::from(llm)..];
    let licensed = args.last().is_some_and(|a| a == "--licensed-teacher");
    let args = &args[..args.len() - usize::from(licensed)];
    let (train, path) = match args {
        [] if !licensed => (false, None),
        [flag, file] if flag == "--student" && !licensed && !file.starts_with('-') => (false, Some(file)),
        [flag, file] if flag == "--distill" && !file.starts_with('-') => (true, Some(file)),
        _ => return Err(crate::help::EVAL.into()),
    };
    let mut replay = Replay::new(llm).or_else(|err| {
        eprintln!("LLM unavailable: {err}; retaining fast predictions");
        Replay::new(false)
    })?;
    let (mut rows, version, corpus) = if v2 {
        (workflows::examples()?, "synthetic-workflows-v2", Corpus::WorkflowsV2)
    } else {
        (examples(), "synthetic-copy-v1", Corpus::CopyV1)
    };
    let teacher = corpus.teacher();
    let n = rows.len();
    let mut counts = HashMap::new();
    rows.retain(|row| {
        let label = corpus.teach(row);
        let valid = row.verified(&label);
        counts.entry((row.split, row.task)).or_insert([0; 2])[usize::from(valid)] += 1;
        valid
    });
    for split in ["train", "validation", "test"] {
        for task in ["complete", "select", "abstain"] {
            let [rejected, verified] = counts[&(split, task)];
            println!("fixture={teacher} split={split} task={task} verified={verified} rejected={rejected}");
        }
    }
    println!("{version} teacher={teacher} rejected={} cpu={} adoption=NA deadline=NA top3=NA (single answer) distribution=blocked", n - rows.len(), std::env::consts::ARCH);
    let copy = if v2 && path.is_some() { Some(Student::fit(&examples(), Corpus::CopyV1, false)?) } else { None };
    let mut training_error = None;
    let trained = if let Some(file) = path.filter(|_| train) {
        match Student::fit(&rows, corpus, licensed) {
            Ok(student) => {
                let validation = rows.iter().filter(|r| r.split == "validation");
                let hits = validation.clone().filter(|row| student.infer(row) == row.answer).count();
                println!("validation={hits}/{} rollout=blocked (synthetic only)", validation.count());
                student.export(file)?;
                Some(student)
            }
            Err(err) => { training_error = Some(err); None }
        }
    } else { None };
    let quantized = path.filter(|_| training_error.is_none()).and_then(|file| match Student::load(file, corpus) {
        Ok(model) => Some(model),
        Err(err) => {
            eprintln!("Student unavailable: {err}; retaining fast predictions");
            if train { training_error = Some(err); }
            None
        }
    });
    if replay.model.is_none() { println!("LLM=NA (use --llm)"); }
    if model::terllm() { println!("LLM selection=unsupported (generation only)"); }
    for task in ["complete", "select", "abstain"] {
        let mut fast = Metrics::default();
        let mut current = Metrics::default();
        let mut students = [Metrics::default(), Metrics::default(), Metrics::default()];
        for row in rows.iter().filter(|r| r.split == "test" && r.task == task) {
            let start = Instant::now();
            let mut options = if row.choices.is_empty() { predict::candidates(&row.context()) } else { row.choices.clone() };
            select(&mut options, row.prefix);
            let baseline = options.first().filter(|_| !tied(&options)).map_or("", |c| c.line.as_str());
            fast.record(row, baseline, baseline, start.elapsed().as_nanos());
            let compatible = copy.as_ref().filter(|_| row.previous.command.ends_with(" list"));
            for (student, metrics) in [trained.as_ref(), quantized.as_ref(), compatible].into_iter().zip(&mut students) {
                if let Some(student) = student {
                    let start = Instant::now();
                    let answer = student.infer(row);
                    metrics.record(row, &answer, baseline, start.elapsed().as_nanos());
                }
            }
            if let Some(conn) = replay.model.as_mut().filter(|_| task == "complete" || !model::terllm()) {
                let start = Instant::now();
                match row.infer(conn) {
                    Ok(Some(answer)) => current.record(row, &answer, baseline, start.elapsed().as_nanos()),
                    Ok(None) => {
                        current.score.invalid += 1;
                        current.record(row, baseline, baseline, start.elapsed().as_nanos());
                    }
                    Err(err) if interrupted(&*err) => return Err(err),
                    Err(err) => {
                        eprintln!("LLM unavailable: {err}; retaining fast predictions");
                        replay.model = None;
                    }
                }
            }
        }
        fast.print("fast", task);
        current.print("llm", task);
        if copy.is_some() {
            students[2].print("copy-v1", task);
            println!("copy-v1 task={task} unsupported={}", fast.score.cases - students[2].score.cases);
        }
        if train { students[0].print(if v2 { "workflow-f32" } else { "copy-f32" }, task); }
        if path.is_some() { students[1].print(if v2 { "workflow-int8" } else { "copy-int8" }, task); }
    }
    training_error.map_or(Ok(()), Err)
}

#[test]
fn teacher_cannot_certify_its_own_mistakes_or_leak_workflows() {
    let mut owners = HashMap::new();
    for mut row in examples() {
        for value in row.previous.output.lines().filter_map(|line| line.split_once(' '))
            .map(|(_, value)| value).chain(row.prefix.split_whitespace().take(1)) {
            assert_eq!(*owners.entry(value.to_string()).or_insert(row.split), row.split);
        }
        assert!(row.verified(&row.teach()));
        assert!(!row.verified("pods logs wrong"));
        row.answer = format!("{}ok; touch forbidden", row.prefix);
        assert!(!row.verified(&row.answer));
    }
}
