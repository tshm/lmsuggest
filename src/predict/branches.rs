use super::{quote, Candidate, Context, Path};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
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

fn scan(git: &Path, base: &str, ctx: &Context<'_>, shell_filter: bool, eligible: impl Fn(&Candidate) -> bool) -> io::Result<Vec<Candidate>> {
    let input = ctx.input;
    let listing = ctx.recent.iter().find(|e| e.same_session && Some(e.cwd.as_str()) == ctx.cwd
        && e.status == 0 && e.command.starts_with("git branch"));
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
    let mut occupied = std::collections::HashSet::new();
    let mut check_head = |dir: &Path| -> io::Result<()> {
        for file in ["HEAD", "rebase-merge/head-name", "rebase-apply/head-name", "BISECT_START"] {
            let head = match read(&dir.join(file), 4096) {
                Err(e) if file != "HEAD" && e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            let value = head.trim_end().trim_start_matches("ref: ");
            if let Some(name) = value.strip_prefix("refs/heads/") {
                occupied.insert(name.to_owned());
            } else if file == "BISECT_START" {
                occupied.insert(value.to_owned());
            }
        }
        Ok(())
    };
    check_head(&common)?;
    match fs::read_dir(common.join("worktrees")) {
        Ok(entries) => for entry in entries {
            if Instant::now() >= deadline { return Ok(Vec::new()); }
            check_head(&entry?.path())?;
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let prefix = &input[base.len()..];
    let recent: Vec<_> = ctx.recent.iter()
        .filter(|e| e.same_session && e.status == 0 && Some(e.cwd.as_str()) == ctx.cwd)
        .filter_map(|e| e.command.strip_prefix("git switch ").or_else(|| e.command.strip_prefix("git checkout ")))
        .filter(|name| name.starts_with(prefix) && !occupied.contains(*name)
            && !name.starts_with('-') && !name.contains(' ')).collect();
    let mut found_latest = false;
    let mut matches = Vec::new();
    let mut add = |name: &str| {
        if name.starts_with(prefix) && name != prefix && !name.starts_with('-') && !name.ends_with(".lock")
            && !occupied.contains(name) {
            let line = format!("{base}{}", quote(name));
            // A full scan is deduplicated by the ranker. Only early exit needs a distinct count here.
            if line.starts_with(input) && (shell_filter || !matches.iter().any(|c: &Candidate| c.line == line)) {
                let listed = listing.is_some_and(|e| e.output.lines().any(|s| s.trim() == name));
                let position = recent.iter().position(|&branch| branch == name);
                if !shell_filter && position.is_none() && !listed && matches.len() >= 3 { return false; }
                let candidate = if let Some(i) = position {
                    found_latest |= i == 0;
                    Candidate::new(line, "Git branch · recent switch".into(), 130. + 1. / (i + 1) as f64)
                } else if listed {
                    Candidate::new(line, "Git branch · this session".into(), 125.)
                } else { Candidate::new(line, "Git branch".into(), 90.) };
                if eligible(&candidate) { matches.push(candidate); }
            }
        }
        !shell_filter && matches.len() >= 3 && (found_latest
            || (recent.is_empty() && (listing.is_none() || matches.iter().filter(|c| c.rank.score > 90.).count() >= 2)))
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
    let packed = common.join("packed-refs");
    match packed.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(matches),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() => return Ok(Vec::new()),
        _ => (),
    }
    let mut reader = BufReader::new(File::open(packed)?);
    let mut line = String::new();
    let mut sorted = false;
    let target = format!("refs/heads/{prefix}");
    loop {
        line.clear();
        if reader.by_ref().take(8192).read_line(&mut line)? == 0 { break; }
        if Instant::now() >= deadline || !line.ends_with('\n') { return Ok(Vec::new()); }
        if line.starts_with("# pack-refs") {
            sorted = line.split_whitespace().any(|word| word == "sorted");
        } else if let Some((_, reference)) = line.trim_end().split_once(' ') {
            if sorted && reference > target.as_str() && !reference.starts_with(&target) { break; }
            if let Some(name) = reference.strip_prefix("refs/heads/") {
                if add(name) { break; }
            }
        }
    }
    Ok(matches)
}

pub fn candidates(ctx: &Context<'_>, shell_filter: bool, eligible: impl Fn(&Candidate) -> bool) -> Option<Vec<Candidate>> {
    let base = ["git switch ", "git checkout "].into_iter().find(|b| ctx.input.starts_with(b))?;
    if ctx.input[base.len()..].starts_with('-') || ctx.input[base.len()..].contains(' ') { return None; }
    let git = Path::new(ctx.cwd?).ancestors().map(|p| p.join(".git")).find(|p| p.exists());
    Some(git.and_then(|path| scan(&path, base, ctx, shell_filter, eligible).ok()).unwrap_or_default())
}
