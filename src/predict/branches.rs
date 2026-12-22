use super::{quote, Candidate, Context, Path};
use std::fs::{self, File};
use std::io::{self, Read};
use std::time::{Duration, Instant};

fn read(path: &Path, limit: u64) -> io::Result<String> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = String::new();
    File::open(path)?.take(limit + 1).read_to_string(&mut text)?;
    if text.len() as u64 > limit { return Err(io::ErrorKind::InvalidData.into()); }
    Ok(text)
}

fn scan(git: &Path, base: &str, input: &str) -> io::Result<Vec<Candidate>> {
    let deadline = Instant::now() + Duration::from_millis(10);
    let dir = if git.is_file() {
        let pointer = read(git, 4096)?;
        git.parent().unwrap().join(pointer.trim_end().strip_prefix("gitdir: ").ok_or(io::ErrorKind::InvalidData)?)
    } else { git.to_owned() };
    let common = match read(&dir.join("commondir"), 4096) {
        Ok(path) => dir.join(path.trim_end()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => dir,
        Err(e) => return Err(e),
    };
    let prefix = &input[base.len()..];
    let mut matches = Vec::new();
    let mut add = |name: &str| {
        if name.starts_with(prefix) && name != prefix && !name.starts_with('-') && !name.ends_with(".lock") {
            let line = format!("{base}{}", quote(name));
            if line.starts_with(input) && !matches.iter().any(|c: &Candidate| c.line == line) {
                matches.push(Candidate::new(line, "Git branch".into(), 90.));
            }
        }
        matches.len() == 3
    };
    let heads = common.join("refs/heads");
    let mut dirs = vec![heads.clone()];
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            other => other?,
        };
        for entry in entries {
            if Instant::now() >= deadline { return Ok(Vec::new()); }
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.strip_prefix(&heads).unwrap().to_str() else { continue };
            let kind = entry.file_type()?;
            if kind.is_dir() && (name.starts_with(prefix) || prefix.starts_with(name)) {
                dirs.push(path);
            } else if kind.is_file() && add(name) { return Ok(matches); }
        }
    }
    // Never claim a unique match after a partial scan.
    match read(&common.join("packed-refs"), 8 << 20) {
        Ok(text) => for line in text.lines() {
            if Instant::now() >= deadline { return Ok(Vec::new()); }
            if let Some((_, name)) = line.split_once(" refs/heads/") {
                if add(name) { break; }
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    Ok(matches)
}

pub fn candidates(ctx: &Context<'_>) -> Option<Vec<Candidate>> {
    let base = ["git switch ", "git checkout "].into_iter().find(|b| ctx.input.starts_with(b))?;
    if ctx.input[base.len()..].starts_with('-') || ctx.input[base.len()..].contains(' ') { return None; }
    let git = Path::new(ctx.cwd?).ancestors().map(|p| p.join(".git")).find(|p| p.exists())?;
    Some(scan(&git, base, ctx.input).unwrap_or_default())
}
