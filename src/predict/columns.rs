use super::{identifier, quote, Candidate, Event};
use crate::store::{Source, Store};
use rusqlite::Result;
use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use sha2::{Digest, Sha256};
use std::path::Path;

struct Table<'a> {
    header: Vec<&'a str>,
    cells: Vec<&'a str>,
}

impl<'a> Table<'a> {
    fn parse(output: &'a str) -> Option<Self> {
        let mut lines = output.lines();
        let header: Vec<_> = lines.next()?.split_whitespace().collect();
        if header.is_empty()
            || header.iter().enumerate().any(|(i, name)| {
                !name.starts_with(char::is_alphabetic) || name.ends_with(':')
                    || !identifier(name) || header[..i].contains(name)
            })
        {
            return None;
        }
        let mut cells = Vec::new();
        for line in lines {
            let start = cells.len();
            cells.extend(line.split_whitespace());
            if cells.len() - start != header.len() {
                return None;
            }
        }
        Some(Self { header, cells })
    }
}

// The label stays in the current capture. Only its fingerprint goes to SQLite.
struct Fields<'a> {
    rows: Vec<(&'a str, &'a str)>,
    table: bool,
    paths: bool,
}

// Git quotes non-ASCII bytes as octal and double quotes as \".
fn git_path(value: &str) -> Option<std::borrow::Cow<'_, str>> {
    if !value.contains('\\') { return Some(value.into()); }
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(b) = bytes.next() {
        out.push(if b != b'\\' { b } else {
            match bytes.next()? {
                b'"' => b'"',
                a @ b'0'..=b'3' => {
                    let b @ b'0'..=b'7' = bytes.next()? else { return None };
                    let c @ b'0'..=b'7' = bytes.next()? else { return None };
                    (a - b'0') * 64 + (b - b'0') * 8 + (c - b'0')
                }
                _ => return None,
            }
        });
    }
    Some(String::from_utf8(out).ok()?.into())
}

fn safe_value(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512
        && !s.starts_with(['-', ':', '/'])
        && !s.contains(['*', '?', '['])
        && !s.chars().any(char::is_control)
        && !s.contains(crate::SHELL_OPERATORS)
        && !s.split('/').any(|part| matches!(part, "." | ".."))
}

fn selector(table: bool, label: &str) -> [u8; 32] {
    Sha256::new().chain_update([table as u8]).chain_update(label).finalize().into()
}

const BULK: [u8; 32] = [0; 32];

fn field_selector(json: bool, table: bool, label: &str) -> [u8; 32] {
    if json {
        Sha256::new().chain_update([2]).chain_update(label).finalize().into()
    } else { selector(table, label) }
}

pub(super) fn label_pair(text: &str) -> Option<(&str, &str)> {
    let (key, value) = text.split_once([':', '='])?;
    field_name(key.trim()).then_some((key.trim(), value.trim()))
}

pub(super) fn json_output(text: &str) -> bool {
    text.trim_start().starts_with(['{', '['])
}

fn json_scalar(value: serde_json::Value) -> Option<String> {
    let text = match value {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) if n.is_u64() => n.to_string(),
        _ => return None,
    };
    field_value(&text).then_some(text)
}

// Validate the entire capture before exposing any cell. Retain duplicates
// during learning: a repeated argument cannot identify a unique cell.
fn json_rows(text: &str) -> Option<Vec<(String, String)>> {
    use serde_json::Value;
    if text.len() > 8192 { return None; }
    let records = match serde_json::from_str(text).ok()? {
        Value::Array(rows) => rows,
        row => vec![row],
    };
    let first = records.first()?.as_object()?;
    let width = first.len();
    if width == 0 || records.iter().skip(1).any(|row| {
        !row.as_object().is_some_and(|map| map.keys().eq(first.keys()))
    }) { return None; }
    // Extra colons indicate duplicate keys (overwritten by serde_json) or nesting.
    if width * records.len() != text.matches(':').count() { return None; }
    let mut cells = Vec::with_capacity(width * records.len());
    for record in records {
        let Value::Object(fields) = record else { return None };
        for (key, value) in fields {
            if !field_name(&key) { return None; }
            cells.push((key, json_scalar(value)?));
        }
    }
    Some(cells)
}

// A Value map would silently overwrite duplicate keys. Visit only top-level
// records and discard unrelated values without materializing nested objects.
struct Projection<'a> {
    selector: &'a [u8; 32],
    rows: Vec<(String, String)>,
}

impl<'de> DeserializeSeed<'de> for &mut Projection<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for &mut Projection<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a record with one safe mapped field")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element_seed(&mut *self)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut cell = None;
        while let Some(key) = map.next_key::<String>()? {
            if field_selector(true, true, &key) != *self.selector {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            if cell.is_some() { return Err(A::Error::custom("duplicate mapped field")); }
            let value = json_scalar(map.next_value()?).ok_or_else(|| A::Error::custom("invalid mapped field"))?;
            cell = Some((key, value));
        }
        self.rows.push(cell.ok_or_else(|| A::Error::custom("missing mapped field"))?);
        Ok(())
    }
}

fn projected_rows(text: &str, selector: &[u8; 32]) -> Option<Vec<(String, String)>> {
    if text.len() > 8192 { return None; }
    let mut projection = Projection { selector, rows: Vec::new() };
    let mut parser = serde_json::Deserializer::from_str(text);
    parser.deserialize_any(&mut projection).ok()?;
    parser.end().ok()?;
    Some(projection.rows)
}

fn field_name(key: &str) -> bool {
    key.starts_with(char::is_alphabetic) && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
}

fn field_value(value: &str) -> bool {
    identifier(value) && safe_value(value) && !value.contains(':')
}

fn json_fields(rows: &[(String, String)]) -> Fields<'_> {
    Fields { rows: rows.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect(), table: true, paths: false }
}

fn git_status(command: &str) -> bool {
    let mut words = command.split_whitespace();
    words.next() == Some("git") && matches!(words.next(), Some("st" | "status"))
}

// Porcelain v2: ordinary records have eight fixed fields before the path.
// Renames, conflicts, submodules and staged-only entries are not add targets.
fn porcelain_v2(line: &str) -> Option<(&str, &str)> {
    if let Some(path) = line.strip_prefix("? ") { return Some(("?", path)); }
    let mut parts = line.strip_prefix("1 ")?.splitn(8, ' ');
    let xy = parts.next()?;
    if !matches!(xy.as_bytes(), b".A" | [b'.' | b'M' | b'A' | b'T', b'M' | b'T']) || parts.next()? != "N..." {
        return None;
    }
    for _ in 0..3 {
        let mode = parts.next()?;
        if mode.len() != 6 || !mode.bytes().all(|b| matches!(b, b'0'..=b'7')) { return None; }
    }
    let head = parts.next()?;
    let index = parts.next()?;
    if !matches!(head.len(), 40 | 64) || index.len() != head.len()
        || !head.bytes().chain(index.bytes()).all(|b| b.is_ascii_hexdigit()) { return None; }
    Some((xy, parts.next()?))
}

// Unlike v1, v2 can honor status.relativePaths. Never choose between
// two existing interpretations of the same record.
fn porcelain_path<'a>(value: &'a str, root: &Path, subdir: &Path, v2: bool) -> Option<&'a str> {
    if v2 {
        let full = git_path(value).filter(|s| safe_value(s))?;
        let local = root.join(subdir).join(full.as_ref()).symlink_metadata();
        if subdir.as_os_str().is_empty() { return local.ok().map(|_| value); }
        match (local, root.join(full.as_ref()).symlink_metadata()) {
            (Ok(_), Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return Some(value),
            (Err(e), Ok(_)) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return None,
        }
    }
    let local = subdir.iter().try_fold(value, |rest, component| {
        let (part, tail) = rest.split_once('/')?;
        (git_path(part)? == component.to_str()?).then_some(tail)
    })?;
    if v2 && !safe_value(&git_path(local)?) { return None; }
    Some(local)
}

impl<'a> Fields<'a> {
    fn parse(source: &'a Event, add: bool, cwd: Option<&str>) -> Self {
        let status = git_status(&source.command);
        if !status && !add {
            if let Some(table) = Table::parse(&source.output).filter(|t| !t.cells.is_empty()) {
                let rows = table.header.iter().copied().cycle().zip(table.cells).collect();
                return Self { rows, table: true, paths: false };
            }
        }
        let flags = source.command.split_whitespace().skip(2).take_while(|word| *word != "--");
        let columns = status && flags.clone().any(|word| word == "--column" || word.starts_with("--column="));
        let porcelain = status && flags.clone().any(|word| word.starts_with("--porcelain"));
        let v2 = porcelain && flags.clone().any(|word| matches!(word, "--porcelain=v2" | "--porcelain=2"));
        if v2 && flags.into_iter().any(|word| word == "-z" || word == "--null") {
            return Self { rows: Vec::new(), table: false, paths: add };
        }
        let repo = cwd.filter(|_| add && status).and_then(|dir| {
            let dir = Path::new(dir);
            let root = dir.ancestors().find(|p| p.join(".git").exists())?;
            Some((root, dir.strip_prefix(root).ok()?))
        });
        let mut rows = Vec::new();
        let mut section = "";
        for line in source.output.lines() {
            let text = line.trim_start();
            // A short XY record can itself end in a colon.
            if !v2 && line == text && line.ends_with(':')
                && !(status && line.as_bytes().get(2) == Some(&b' ')) {
                section = match line {
                    "コミット予定ではない変更 :" | "コミット予定ではない変更:" if status => "Changes not staged for commit:",
                    "未追跡ファイル:" | "未追跡ファイル :" if status => "Untracked files:",
                    _ => line,
                };
                continue;
            }
            // Git's index column and long-format headings determine eligibility,
            // not which paths the user prefers or what command consumes them.
            let (label, value) = if v2 {
                let Some(pair) = porcelain_v2(line) else { continue };
                if pair.1.starts_with('"') != pair.1.ends_with('"') { continue; }
                pair
            } else if status {
                match line.as_bytes() {
                    [b' ', ..] if !section.is_empty() => match section {
                        "Changes not staged for commit:" => {
                            let Some(path) = text.strip_prefix("modified:").or_else(|| text.strip_prefix("変更 :")) else { continue };
                            (section, path.trim_start())
                        }
                        // Capture replaces Git's single indent tab with one space.
                        "Untracked files:" if !columns && !text.starts_with('(') => (section, &line[1..]),
                        _ => continue,
                    },
                    [b'?', b'?', b' ', ..] | [b' ' | b'M' | b'A' | b'T', b'M' | b'T', b' ', ..] =>
                        (&line[..2], &line[3..]),
                    _ => continue,
                }
            } else if let Some(pair) = label_pair(text) {
                pair
            } else if let Some((label, value)) = text.split_once(": ").or_else(|| text.split_once('=')) {
                (label, value.trim_start())
            } else if let Some((label, value)) = text.split_once(char::is_whitespace) {
                (label, value.trim_start())
            } else if !section.is_empty() || add {
                (section, text)
            } else {
                continue;
            };
            let mut value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
            if add && status {
                if porcelain {
                    let Some((root, subdir)) = repo else { continue };
                    let Some(path) = porcelain_path(value, root, subdir, v2) else { continue };
                    if v2 {
                        rows.push((label, path));
                        continue;
                    }
                    value = path;
                }
                let Some(path) = git_path(value).filter(|path| safe_value(path)) else { continue };
                if let Some((root, subdir)) = repo.filter(|(_, subdir)| !subdir.as_os_str().is_empty()) {
                    // An alias can change formats; status.relativePaths=false can
                    // also make short output root-relative. Never guess between files.
                    if source.command.split_whitespace().nth(1) == Some("st")
                        || root.join(subdir).join(path.as_ref()).symlink_metadata().is_err()
                        || (!porcelain && !matches!(root.join(path.as_ref()).symlink_metadata(),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound)) { continue; }
                }
            } else if !safe_value(value) || value.contains(['\'', '"']) {
                continue;
            }
            // For an unknown listing, only offer existing relative paths on cold start.
            if add && !status && !cwd.is_some_and(|dir| Path::new(dir).join(value).exists()) {
                continue;
            }
            rows.push((label, value));
        }
        Self { rows, table: false, paths: add }
    }

    fn width(&self) -> usize {
        if self.paths { self.rows.len().min(2) } else { 0 }
    }
}

// Quoting protects the outer shell, not a second interpreter or command wrapper.
pub(super) fn runs_code(words: &[String]) -> bool {
    let Some(cmd) = words.first() else { return false };
    let name = cmd.rsplit('/').next().unwrap();
    match name {
        "sh" | "bash" | "dash" | "ksh" | "zsh" | "fish" | "eval" | "exec" | "source" | "."
        | "command" | "env" | "sudo" | "doas" | "su" | "xargs" | "ssh" => true,
        "python" | "python3" | "node" | "ruby" | "perl" | "php" =>
            words.iter().any(|w| matches!(w.as_str(), "-c" | "-e" | "-r" | "--eval" | "--print")),
        _ => false,
    }
}

// A sequence can look past a check, but must still bind only the learned
// field in this execution. Never pass a captured value to an interpreter.
fn sequence_cells<'a>(source: &'a Event, head: &str) -> impl Iterator<Item = (String, &'a str)> {
    let eligible = source.status == 0 && !source.incomplete && !source.output.is_empty()
        && shlex::split(head).is_some_and(|words| !runs_code(&words));
    eligible.then(|| Fields::parse(source, false, None)).into_iter().flat_map(|fields| {
        let table = fields.table;
        fields.rows.into_iter().filter(|(_, value)| identifier(value)).map(move |(label, value)| {
            let key = sha2::digest::Output::<Sha256>::from(selector(table, label));
            (format!("{key:x}"), value)
        })
    })
}

pub(crate) fn sequence_field(source: &Event, head: &str, arg: &str) -> Option<String> {
    let mut found = sequence_cells(source, head).filter(|(_, value)| *value == arg);
    let (field, _) = found.next()?;
    found.next().is_none().then_some(field)
}

pub(crate) fn sequence_values<'a>(source: &'a Event, head: &'a str, field: &'a str) -> impl Iterator<Item = &'a str> {
    sequence_cells(source, head).filter_map(move |(key, value)| (key == field).then_some(value))
}

pub fn observe(db: &Store, project: &str, source: &Event, consumer: &Event) -> Result<()> {
    if source.status != 0 || consumer.status != 0 || source.output.is_empty() || source.incomplete
        || source.cwd != consumer.cwd || source.command.contains(crate::SHELL_OPERATORS)
        || consumer.command.contains(crate::SHELL_OPERATORS)
    {
        return Ok(());
    }
    let Some(words) = shlex::split(&consumer.command) else { return Ok(()) };
    let add = matches!(words.as_slice(), [tool, verb, _] if tool == "git" && verb == "add");
    if words.len() < 2 || runs_code(&words) { return Ok(()); }
    let json;
    let structured = json_output(&source.output);
    let fields = if structured {
        if add { return Ok(()); }
        let Some(rows) = json_rows(&source.output) else { return Ok(()) };
        json = rows;
        json_fields(&json)
    } else { Fields::parse(source, add, (!source.cwd.is_empty()).then_some(&source.cwd)) };
    if add && words[2] == "." && fields.width() > 0 {
        return db.record_output(project, &source.command, "git add", &BULK, &source.output, fields.width());
    }
    let mut matched = None;
    for (slot, arg) in words.iter().enumerate().skip(1) {
        if fields.table && !identifier(arg) { continue; }
        for &(label, value) in &fields.rows {
            let same = if add { git_path(value).is_some_and(|path| path == *arg) } else { arg == value };
            if same && matched.replace((slot, label)).is_some() {
                return Ok(()); // Ambiguous row, column or argument position.
            }
        }
    }
    if let Some((slot, label)) = matched {
        let Ok(prefix) = shlex::try_join(words[..slot].iter().map(String::as_str)) else { return Ok(()) };
        db.record_output(project, &source.command, &prefix, &field_selector(structured, fields.table, label), &words[slot], 0)?;
    }
    Ok(())
}

fn archive(source: &Event, head: &str, raw: &str, cwd: Option<&str>) -> Option<Vec<Candidate>> {
    if !matches!(head, "tar -tf" | "unzip -l")
        || !matches!(source.command.split_whitespace().nth(1), Some("build" | "package")) {
        return None;
    }
    let mut artifacts = source.output.lines().filter_map(|line| {
        let line = line.trim_start();
        line.strip_prefix("Artifact written to ").map(str::trim_start).or_else(|| {
            let (label, path) = label_pair(line)?;
            label.eq_ignore_ascii_case("artifact").then_some(path)
        })
    });
    let path = artifacts.next()?;
    let matches = if head == "unzip -l" { path.ends_with(".zip") }
        else { [".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tar.xz", ".tar.zst"].iter().any(|ext| path.ends_with(ext)) };
    if artifacts.next().is_some() || !matches || !source.same_session || source.distance != 1
        || source.status != 0 || source.incomplete || source.age >= 300
        || !safe_value(path.strip_prefix("./").unwrap_or(path)) || path.contains(':')
        || source.command.contains(crate::SHELL_OPERATORS) {
        return Some(vec![]);
    }
    // Replay has no filesystem snapshot. In a live shell reject missing files and symlink escapes.
    if let Some(dir) = cwd {
        if !Path::new(dir).join(path).canonicalize().is_ok_and(|p| p.starts_with(dir) && p.is_file()) {
            return Some(vec![]);
        }
    }
    let arg = super::PathPrefix::parse(raw).and_then(|p| p.complete(path));
    Some(arg.filter(|s| s.len() > raw.len()).map(|s| {
        Candidate::new(format!("{head} {s}"), "build artifact · this session · 1 command ago".into(), 125.)
    }).into_iter().collect())
}

// Some(empty) means a known slot is missing in this capture. Don't fill it
// from stale history, a different column or the model.
pub fn candidates(db: &Store, project: &str, source: &Event, input: &str, cwd: Option<&str>)
    -> Result<Option<Vec<Candidate>>>
{
    if cwd.is_some_and(|dir| dir != source.cwd) || super::unsafe_operators(input) {
        return Ok(None);
    }
    // A space inside a quoted filename does not start another argument.
    let Some((head, words)) = super::argument_head(input) else { return Ok(None) };
    if let Some(items) = archive(source, head, &input[head.len()+1..], cwd) {
        return Ok(Some(items));
    }
    if runs_code(&words) { return Ok(None); }
    let Ok(prefix) = shlex::try_join(words.iter().map(String::as_str)) else { return Ok(None) };
    let add = prefix == "git add";
    let path = add.then(|| super::PathPrefix::parse(&input[head.len()+1..])).flatten();
    let eligible = source.status == 0 && !source.incomplete && !source.output.is_empty();
    let structured = json_output(&source.output);
    let paths = (add && eligible && !structured).then(|| Fields::parse(source, true, cwd));
    let width = paths.as_ref().map_or(0, Fields::width);
    let votes = db.output_votes(project, &source.command, &prefix, width)?;
    let learned = votes.first().is_some_and(|v| v.1 >= 2);
    let json = if !structured || !eligible || add { None }
        else if learned && votes.len() == 1 { projected_rows(&source.output, &votes[0].0) }
        else { json_rows(&source.output) };
    if !learned && width == 0 && !(add && git_status(&source.command)) {
        let mut producer = source.command.split_whitespace();
        if eligible && !add && source.same_session && source.age < 300 && words.len() == 2
            && producer.next() == Some(words[0].as_str())
            && matches!(producer.next(), Some("publish" | "pending" | "list" | "show" | "create" | "build" | "get")) {
            let single = if structured {
                json.as_deref().and_then(|rows| match rows {
                    [(key, value)] => Some((key.as_str(), value.as_str())),
                    _ => None,
                })
            } else {
                label_pair(source.output.trim())
            };
            if let Some((key, value)) = single.filter(|(_, v)| field_value(v)) {
                if !matches!(key, "active" | "current" | "target" | "command" | "instruction" | "message" | "error") {
                    let line = format!("{head} {}", quote(value));
                    if line.len() > input.len() && line.starts_with(input) {
                        return Ok(Some(vec![Candidate::new(line, "unique output field · this session".into(), 125.)]));
                    }
                }
            }
        }
        return Ok(None);
    }
    let mut out = Vec::new();
    if !eligible { return Ok(Some(out)); }
    let fields = if structured {
        let Some(rows) = &json else { return Ok(Some(out)) };
        json_fields(rows)
    } else { paths.unwrap_or_else(|| Fields::parse(source, false, cwd)) };
    // In a table, conflicting columns change the meaning of the argument.
    // In a listing, different labels can be competing valid choices.
    if fields.table && votes.len() > 1 { return Ok(Some(out)); }
    if !add && !fields.table && fields.rows.iter().enumerate().any(|(i, (key, _))|
        fields.rows[..i].iter().any(|(prior, _)| prior == key)) {
        return Ok(Some(out));
    }
    let total: usize = votes.iter().map(|v| v.1).sum();
    let mut push = |value: &str, key: [u8; 32], base: f64| {
        let count = votes.iter().find(|v| v.0 == key).map_or(0, |v| v.1);
        if count < 2 && !add { return; }
        let arg = if add {
            let Some(arg) = path.as_ref().and_then(|p| p.complete(value)) else { return };
            arg
        } else { quote(value) };
        let line = format!("{head} {arg}");
        if line.len() <= input.len() || !line.starts_with(input) { return; }
        let candidate = if count >= 2 {
            let kind = if fields.table { "column" } else { "output preference" };
            let reason = format!("learned {kind} · project · {count}/{total} distinct");
            // On equal support prefer an individual path over staging everything.
            let order = if add && key != BULK { base / 1000. } else { 0. };
            Candidate::new(line, reason, 130. + 20. * count as f64 / total as f64 + order)
                .sourced(if fields.table { Source::Column } else { Source::Personal })
        } else {
            Candidate::new(line, "path from output · this session".into(), base)
        };
        out.push(candidate);
    };
    let mut seen = std::collections::HashSet::new();
    for (i, &(label, value)) in fields.rows.iter().enumerate() {
        if structured && !seen.insert((label, value)) { continue; }
        if !fields.table || identifier(value) {
            let value = if add {
                let Some(path) = git_path(value) else { continue };
                path
            } else { value.into() };
            push(&value, field_selector(structured, fields.table, label), 125. - i as f64);
        }
    }
    if width > 0 { push(".", BULK, 124.5); }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(command: &str, output: &str) -> Event {
        Event {
            command: command.into(),
            output: output.into(),
            status: 0,
            cwd: String::new(),
            age: 0,
            same_session: true,
            distance: 1,
            incomplete: false,
        }
    }

    #[test]
    fn porcelain_v2_excludes_metadata_and_unsupported_records() {
        let hash = "a".repeat(64);
        let fields = format!("N... 100644 100644 100644 {hash} {hash}");
        let row = format!("1 .M {fields} name with spaces");
        assert_eq!(porcelain_v2(&row), Some((".M", "name with spaces")));
        for line in ["# branch.head main", "! ignored", "1 .M N... too short", "u UU conflict",
                     &format!("1 M. {fields} staged"), &format!("2 RM {fields} R100 new\told"),
                     &format!("1 .M {fields}"), &format!("1 .M {fields}x forged")] {
            assert!(porcelain_v2(line).is_none(), "{line}");
        }
    }

    #[test]
    fn archive_listing_needs_one_fresh_local_artifact() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let predict = |source: &Event, input, cwd| candidates(&db, "p", source, input, cwd).unwrap().unwrap_or_default();
        let mut build = event("tool build", "completed\nArtifact written to dist/demo file.tar");
        assert_eq!(predict(&build, "tar -tf ", None)[0].line, "tar -tf 'dist/demo file.tar'");
        for input in ["tar -xf ", "tar -tf another ", "unzip -l "] {
            assert!(predict(&build, input, None).is_empty());
        }
        assert!(predict(&build, "tar -tf ", Some("/other")).is_empty());
        for bad in [Event { status: 1, ..build.clone() }, Event { incomplete: true, ..build.clone() },
                    Event { age: 300, ..build.clone() }, Event { same_session: false, ..build.clone() }] {
            assert!(predict(&bad, "tar -tf ", None).is_empty());
        }
        for path in ["../bad.tar", "/tmp/other.tar", "--help.tar", "host:file.tar", "$(id).tar",
                     "one.tar\nArtifact written to two.tar", "one.tar\nArtifact:two.tar", "./../bad.tar"] {
            build.output = format!("Artifact written to {path}");
            assert!(predict(&build, "tar -tf ", None).is_empty(), "{path}");
        }
        build.output = "Artifact:./file.zip".into();
        assert_eq!(predict(&build, "unzip -l ", None)[0].line, "unzip -l ./file.zip");
    }

    #[test]
    fn structured_values_require_unique_current_evidence() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let predict = |text| candidates(&db, "p", &event("fleet list", text), "fleet logs ", None).unwrap().unwrap_or_default();
        assert_eq!(predict(r#"[{"node":"api-7"}]"#)[0].line, "fleet logs api-7");
        assert_eq!(predict("node=api-8")[0].line, "fleet logs api-8");
        for text in [r#"{"x":"a","x":"b"}"#, r#"{"x":"a""#, r#"[{"x":"a"},{"x":"b"}]"#,
                     r#"{"x":"a","extra":null}"#, r#"{"x":"a","nested":{"id":42}}"#,
                     r#"{"x":"--force"}"#, r#"{"x":"run echo hi"}"#, "node: a\nnode: b"] {
            assert!(predict(text).is_empty(), "{text}");
        }
        for id in ["41", "42"] {
            let source = event("fleet list", &format!(r#"{{"id":{id},"name":"api"}}"#));
            observe(&db, "p", &source, &event(&format!("fleet logs {id}"), "")).unwrap();
        }
        assert_eq!(predict(r#"[{"name":"worker","id":43}]"#)[0].line, "fleet logs 43");
        assert_eq!(predict(r#"{"id":44,"extra":{"id":99},"notes":null}"#)[0].line, "fleet logs 44");
        assert!(predict(r#"{"name":"worker"}"#).is_empty());
        assert!(predict("json:id NAME\n44 worker").is_empty());
        for id in ["51", "52"] {
            let source = event("tasks list", &format!("node:{id}"));
            observe(&db, "p", &source, &event(&format!("open {id}"), "")).unwrap();
        }
        let source = event("tasks list", "node:53");
        assert_eq!(candidates(&db, "p", &source, "open ", None).unwrap().unwrap()[0].line, "open 53");
        let truncated = Event { incomplete: true, ..event("fleet list", r#"{"id":44}"#) };
        assert!(candidates(&db, "p", &truncated, "fleet logs ", None).unwrap().unwrap().is_empty());
    }

    #[test]
    fn learned_json_arrays_use_keys_not_positions_or_frequency() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        for (text, selected) in [
            (r#"[{"id":1,"name":"east"},{"id":2,"name":"west"}]"#, "west"),
            (r#"[{"name":"north","id":3},{"id":4,"name":"south"}]"#, "north"),
        ] {
            observe(&db, "p", &event("fleet list", text), &event(&format!("fleet logs {selected}"), "")).unwrap();
        }
        let predict = |text, input| candidates(&db, "p", &event("fleet list", text), input, None).unwrap().unwrap();
        let data = r#"[{"name":"api","id":9},{"id":7,"name":"web"},{"id":8,"name":"api"}]"#;
        let choices = predict(data, "fleet logs ");
        assert_eq!(choices.iter().map(|c| c.line.as_str()).collect::<Vec<_>>(), ["fleet logs api", "fleet logs web"]);
        assert_eq!(choices[0].rank.score, choices[1].rank.score);
        let mixed = r#"[{"extra":{"name":"hidden"},"note":"in progress","name":"api","url":"x:y"},
                        {"name":"web","active":true,"note":null,"nested":[{"id":3}]}]"#;
        let choices = predict(mixed, "fleet logs ");
        assert_eq!(choices.iter().map(|c| c.line.as_str()).collect::<Vec<_>>(), ["fleet logs api", "fleet logs web"]);
        let narrowed = predict(data, "fleet logs w");
        assert_eq!(narrowed.len(), 1);
        assert_eq!(narrowed[0].line, "fleet logs web");
        for text in [r#"[{"name":"abc"},{"id":4}]"#, r#"[{"name":"abc"},{"name":"--force"}]"#,
            r#"[{"name":"abc"},{"name":"$(id)"}]"#, r#"[{"name":"abc"},null]"#,
            r#"[{"name":"abc"},{"name":"a","name":"b"}]"#, r#"[{"name":"abc"},"#,
            r#"[{"name":"abc"},{"name":"a","na\u006de":"b"}]"#, r#"{"name":null}"#,
            r#"[{"name":"abc"},{"nested":{"name":"def"}}]"#, r#"{"name":["abc"]}"#,
            r#"{"name":"abc"} garbage"#, r#"[[{"name":"abc"}]]"#,
            &format!("[{}{{\"name\":\"end\"}}]", "{\"name\":\"abc\"},".repeat(600))] {
            assert!(predict(text, "fleet logs ").is_empty(), "{text}");
        }
    }

    #[test]
    fn output_cannot_supply_code_even_from_a_preexisting_mapping() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let current = event("inspect", "job: echo example");
        for prefix in ["sh -c", "/bin/bash -lc", "eval", "python3 -c", "env sh -c"] {
            for value in ["echo first", "echo second"] {
                let source = event("inspect", &format!("job: {value}"));
                let target = event(&format!("{prefix} '{value}'"), "");
                observe(&db, "p", &source, &target).unwrap();
            }
            assert!(db.output_votes("p", "inspect", prefix, 0).unwrap().is_empty());
            for value in ["echo first", "echo second"] {
                db.record_output("p", "inspect", prefix, &selector(false, "job"), value, 0).unwrap();
            }
            assert!(candidates(&db, "p", &current, &format!("{prefix} "), None).unwrap().is_none());
        }
    }

    #[test]
    fn only_distinct_unique_successes_teach_the_same_slot() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let learn = |project, source: &Event, target: &Event| observe(&db, project, source, target).unwrap();
        let predict = |project, source: &Event, input| candidates(&db, project, source, input, None).unwrap();
        let one = event("tool list", "CODE NAME\n841 api");
        let two = event("tool list", "NAME CODE\nqueue 852");
        let target = event("tool logs --job 852", "");
        let current = event("tool list", "CODE NAME\n927 worker");
        let input = "tool logs --job ";
        for _ in 0..2 {
            learn("p", &one, &event("tool logs --job 841", ""));
        }
        learn("other", &two, &target);
        learn("p", &Event { status: 1, ..two.clone() }, &target);
        learn("p", &two, &Event { status: 1, ..target.clone() });
        for output in [
            "CODE NAME\n852 852",
            "CODE NAME\n852 api\n852 db",
            "CODE CODE\n852 db",
            "CODE NAME\n852",
        ] {
            learn("p", &event("tool list", output), &target);
        }
        assert!(predict("p", &current, input).is_none());
        learn("p", &two, &target);
        assert!(predict("other", &current, input).is_none());
        assert!(predict("p", &current, "tool logs ").is_none());
        assert!(predict("p", &current, "tool show --job ").is_none());
        assert!(predict("p", &event("tool next", &current.output), input).is_none());
        assert_eq!(predict("p", &current, input).unwrap()[0].line, "tool logs --job 927");
        let reordered = event("tool list", "NAME CODE\nother 634");
        assert_eq!(predict("p", &reordered, input).unwrap()[0].line, "tool logs --job 634");
        learn("p", &current, &event("tool logs --job worker", ""));
        assert!(predict("p", &current, input).unwrap().is_empty());
    }
}
