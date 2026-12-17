use super::*;
use sha2::{Digest, Sha256};

// A local log-linear pointer model. Learn which field labels predict the
// continuation, without learning any vocabulary of tools or identifiers.
const WIDTH: usize = 32;
const FORMAT: &str = "copy-v1-int8";
pub(super) struct Student([f32; WIDTH]);

impl Student {
    fn features<'a>(row: &'a Example) -> impl Iterator<Item = (&'a str, usize)> {
        row.previous.output.lines().filter_map(|line| {
            let (field, value) = line.split_once(' ')?;
            if !row.choices.is_empty() && !row.choices.iter().any(|item| item.line.strip_prefix(row.prefix) == Some(value)) { return None; }
            Some((value, usize::from(Sha256::digest(field)[0]) % WIDTH))
        })
    }

    pub fn fit(rows: &[Example], mut teacher: Option<&mut BufReader<UnixStream>>) -> Result<Self> {
        let mut train = vec![];
        let mut tasks = HashSet::new();
        for row in rows.iter().filter(|r| r.split == "train") {
            let label = match &mut teacher {
                Some(conn) => row.infer(conn)?,
                None => Some(row.teach()),
            };
            let Some(label) = label.filter(|line| row.verified(line)) else { continue };
            tasks.insert(row.task);
            train.push((row, label));
        }
        println!("verified_train={} teacher={} base=copy-v1-f32 epochs=20 lr=0.25", train.len(), if teacher.is_some() { "licensed-local-ChatML" } else { "local-transducer-v1" });
        if tasks.len() != 3 { return Err("insufficient verified teacher examples across tasks".into()); }
        let mut weights = [0f32; WIDTH];
        for _ in 0..20 {
            for (row, answer) in &train {
                for (value, slot) in Self::features(row) {
                    let target = u8::from(answer.strip_prefix(row.prefix) == Some(value));
                    weights[slot] += 0.25 * (f32::from(target) - (1. + (-weights[slot]).exp()).recip());
                }
            }
        }
        Ok(Self(weights))
    }

    pub fn infer(&self, row: &Example) -> String {
        let mut best = 0.;
        let mut reply = String::new();
        for (value, slot) in Self::features(row) {
            if self.0[slot] > best {
                best = self.0[slot];
                reply = format!("{}{value}", row.prefix);
            } else if self.0[slot] == best { reply.clear(); }
        }
        if !reply.is_empty() && !permitted(row.prefix, &llm(reply.clone())) { reply.clear(); }
        reply
    }

    pub fn export(&self, path: &str) -> Result<()> {
        let scale = self.0.iter().fold(0f32, |a, b| a.max(b.abs())) / 127.;
        let weights = self.0.map(|w| (w / scale).round() as i8);
        let file = File::create_new(path)?;
        serde_json::to_writer(file, &(FORMAT, scale, weights))?;
        Ok(())
    }

    pub fn load(path: &str) -> Result<Self> {
        let file = File::open(path)?;
        if !file.metadata()?.is_file() || file.metadata()?.len() > 4096 { return Err("invalid student file".into()); }
        let (format, scale, weights): (String, f32, [i8; WIDTH]) = serde_json::from_reader(file)?;
        if format != FORMAT || !(scale > 0. && scale <= 1.) { return Err("unsupported student format".into()); }
        Ok(Self(weights.map(|w| f32::from(w) * scale)))
    }
}
