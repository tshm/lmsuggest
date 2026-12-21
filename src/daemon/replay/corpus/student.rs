use super::*;
use sha2::{Digest, Sha256};
use std::os::{fd::AsRawFd, unix::{ffi::OsStrExt, fs::OpenOptionsExt}};

// A local log-linear pointer model. Learn which field labels predict the
// continuation, without learning any vocabulary of tools or identifiers.
const WIDTH: usize = 32;

pub(super) struct Student {
    weights: [f32; WIDTH],
    corpus: Corpus,
}

impl Student {
    // Enumerate suffixes without reading task, split, expected answer or teacher.
    // The v2 learner jointly scores an action and a pointer into the output.
    fn features(row: &Example, corpus: Corpus, mut visit: impl FnMut(&str, &str, usize)) {
        let mut emit = |verb: &str, id: &str, slot| {
            if row.choices.is_empty() || row.choices.iter().any(|c|
                c.line.strip_prefix(row.prefix).and_then(|s| s.strip_prefix(verb)) == Some(id)) {
                visit(verb, id, slot);
            }
        };
        if corpus == Corpus::CopyV1 {
            for (field, value) in row.previous.output.lines().filter_map(|line| line.split_once(' ')) {
                emit("", value, usize::from(Sha256::digest(field)[0]) % WIDTH);
            }
            return;
        }
        let reverse = row.previous.output.starts_with("ID STATE\n");
        let fields = row.previous.output.lines().filter_map(|line| {
            let (a, b) = line.split_once(' ')?;
            let (state, id) = if reverse { (b, a) } else { (a, b) };
            (matches!(state, "old" | "current") && id.bytes().all(|c| c.is_ascii_alphanumeric()))
                .then_some((state, id))
        });
        let multiple = fields.clone().filter(|(state, _)| *state == "current").nth(1).is_some();
        let context = usize::from(row.prefix.split_whitespace().count() > 1) * 2
            + usize::from(row.previous.status != 0);
        let group = if multiple { 4 } else { context };
        for (state, id) in fields {
            let offset = (group * 2 + usize::from(state == "current")) * 3;
            for (i, verb) in ["", "inspect ", "retry "].into_iter().enumerate() {
                emit(verb, id, offset + i);
            }
        }
    }

    pub fn fit(rows: &[Example], corpus: Corpus, licensed: bool) -> Result<Self> {
        // Never borrow a resident teacher: it may be a different ChatML model.
        let mut teacher = licensed.then(|| model::Model::new(model::Server::default()));
        if licensed {
            if model::terllm() { return Err("teacher must support ChatML selection".into()); }
            println!("licensed_teacher={:?}", model::model_path().canonicalize()?);
        }
        let mut train = vec![];
        let mut counts = HashMap::new();
        for row in rows.iter().filter(|r| r.split == "train") {
            let label = match &mut teacher {
                Some(model) => {
                    let cancel = AtomicBool::new(false);
                    if row.choices.is_empty() {
                        Some(model.generate(prompt(&row.context(), &[]), row.prefix, &cancel)?)
                    } else {
                        let reply = model.generate(selection_prompt(&row.context(), &row.choices), "", &cancel)?;
                        match decision(&reply, row.choices.len()) {
                            Decision::Pick(i) => Some(row.choices[i].line.clone()),
                            Decision::Abstain => Some(String::new()),
                            _ => None,
                        }
                    }
                }
                None => Some(corpus.teach(row)),
            };
            let label = label.filter(|line| row.verified(line));
            counts.entry(row.task).or_insert([0; 2])[usize::from(label.is_some())] += 1;
            if let Some(label) = label { train.push((row, label)); }
        }
        let source = if licensed { "licensed-local-ChatML" } else { corpus.teacher() };
        let base = if corpus == Corpus::WorkflowsV2 { "workflow-v2-f32" } else { "copy-v1-f32" };
        println!("verified_train={} rejected_train={} teacher={source} base={base} epochs=20 lr=0.25 weights_bytes={}",
            train.len(), rows.iter().filter(|r| r.split == "train").count() - train.len(), WIDTH * size_of::<f32>());
        let mut covered = true;
        for task in ["complete", "select", "abstain"] {
            let [rejected, verified] = counts.get(task).copied().unwrap_or_default();
            if licensed { println!("teacher={source} split=train task={task} verified={verified} rejected={rejected}"); }
            covered &= verified > 0;
        }
        if !covered { return Err("insufficient verified teacher examples across tasks".into()); }
        let mut weights = [0f32; WIDTH];
        for _ in 0..20 {
            for (row, answer) in &train {
                let suffix = answer.strip_prefix(row.prefix);
                Self::features(row, corpus, |verb, id, slot| {
                    let target = u8::from(suffix.and_then(|s| s.strip_prefix(verb)) == Some(id));
                    weights[slot] += 0.25 * (f32::from(target) - (1. + (-weights[slot]).exp()).recip());
                });
            }
        }
        Ok(Self { weights, corpus })
    }

    pub fn infer(&self, row: &Example) -> String {
        let mut best = 0.;
        let mut reply = String::new();
        Self::features(row, self.corpus, |verb, id, slot| {
            if self.weights[slot] > best {
                best = self.weights[slot];
                reply = format!("{}{verb}{id}", row.prefix);
            } else if self.weights[slot] == best { reply.clear(); }
        });
        if !reply.is_empty() && !permitted(row.prefix, &llm(reply.clone())) { reply.clear(); }
        reply
    }

    pub fn export(&self, path: &str) -> Result<()> {
        let scale = self.weights.iter().fold(0f32, |a, b| a.max(b.abs())) / 127.;
        if !(scale > 0. && scale <= 1.) { return Err("invalid student scale".into()); }
        let weights = self.weights.map(|w| (w / scale).round() as i8);
        let parent = Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let file = File::options().write(true).custom_flags(libc::O_TMPFILE).mode(0o600).open(parent)?;
        serde_json::to_writer(&file, &(self.corpus.format(), scale, weights))?;
        file.sync_all()?;
        let src = std::ffi::CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let dest = std::ffi::CString::new(Path::new(path).as_os_str().as_bytes())?;
        // An unnamed inode disappears on interruption. linkat never overwrites a target.
        if unsafe { libc::linkat(libc::AT_FDCWD, src.as_ptr(), libc::AT_FDCWD, dest.as_ptr(), libc::AT_SYMLINK_FOLLOW) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    pub fn load(path: &str, corpus: Corpus) -> Result<Self> {
        let start = Instant::now();
        let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > 4096 { return Err("invalid student file".into()); }
        let (schema, scale, weights): (String, f32, [i8; WIDTH]) = serde_json::from_reader(file)?;
        if schema != corpus.format() || !(scale > 0. && scale <= 1.) { return Err("unsupported student format".into()); }
        let weights = weights.map(|w| f32::from(w) * scale);
        println!("student={schema} file_bytes={} load_ns={} rollout=blocked", meta.len(), start.elapsed().as_nanos());
        Ok(Self { weights, corpus })
    }
}
