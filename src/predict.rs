pub mod branches;
pub mod columns;
pub mod recovery;
pub mod transfer;

use crate::{Candidate, Context, Event};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

fn quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_alphanumeric() || "_./@:+-".contains(c))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
// Only permit literal space/quote escapes in path arguments. Keep the
// general shell-operator policy for every other command and escape.
pub fn unsafe_operators(line: &str) -> bool {
    if !line.contains('\\') || !["cd ", "git add ", "tar -tf ", "unzip -l "].iter().any(|p| line.starts_with(p)) {
        return line.contains(crate::SHELL_OPERATORS);
    }
    unsafe_path_operators(line)
}

pub(crate) fn unsafe_path_operators(line: &str) -> bool {
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if !matches!(chars.next(), Some(' ' | '\'' | '"') | None) { return true; }
        } else if crate::SHELL_OPERATORS.contains(&c) { return true; }
    }
    false
}

pub(crate) fn argument_head(input: &str) -> Option<(&str, Vec<String>)> {
    input.rmatch_indices(' ').find_map(|(i, _)| {
        let head = &input[..i];
        shlex::split(head).map(|words| (head, words))
    })
}

struct PathPrefix<'a> {
    raw: &'a str,
    value: String,
    close: &'static str,
}

impl<'a> PathPrefix<'a> {
    fn parse(raw: &'a str) -> Option<Self> {
        // shlex does not model Zsh globbing, brace or filename expansion.
        if raw.contains(['{', '}', '*', '?', '[', '~', '=', '(', ')', '^']) { return None; }
        if let Some(before) = raw.strip_suffix('\\') {
            let mut prefix = Self::parse_plain(before)?;
            prefix.close = match prefix.close {
                "" => "\\",
                "\"" => "\\\"",
                _ => return None,
            };
            prefix.raw = raw;
            return Some(prefix);
        }
        Self::parse_plain(raw)
    }

    fn parse_plain(raw: &'a str) -> Option<Self> {
        if raw.is_empty() { return Some(Self { raw, value: String::new(), close: "" }); }
        for close in ["", "'", "\""] {
            let Some(mut words) = shlex::split(&format!("{raw}{close}")) else { continue };
            if words.len() != 1 { return None; }
            return Some(Self { raw, value: words.pop()?, close });
        }
        None
    }

    fn complete(&self, path: &str) -> Option<String> {
        let mut rest = path.strip_prefix(&self.value)?;
        if crate::sensitive(path.trim_start()) { return None; }
        let escaped = if self.close.starts_with('\\') {
            if self.close == "\\\"" && !rest.starts_with('"') { return None; }
            if !rest.starts_with([' ', '\'', '"']) { return None; }
            let (first, tail) = rest.split_at(1);
            rest = tail;
            first
        } else { "" };
        let suffix = match self.close {
            "'" => format!("{}'", rest.replace('\'', "'\\''")),
            "\"" | "\\\"" => format!("{}\"", rest.replace('"', "\\\"")),
            _ => quote(rest),
        };
        let arg = format!("{}{escaped}{suffix}", self.raw);
        (shlex::split(&arg)?.as_slice() == [path]).then_some(arg)
    }
}

// Rebuild the destination, never the remote command or arbitrary SSH options.
pub(super) fn destination(s: &str, cmd: &str, input: &str) -> Option<String> {
    let mut words = shlex::Shlex::new(s);
    let source = words.next()?;
    if !matches!(source.as_str(), "ssh" | "ssh-copy-id") { return None; }
    let mut port = None;
    let mut user = None;
    let mut host = None;
    while let Some(word) = words.next() {
        if word == "--" {
            if host.is_none() { host = words.next(); }
            break;
        }
        let Some(options) = word.strip_prefix('-') else {
            if host.is_some() { break; } // Start of the remote command.
            host = Some(word);
            if source != "ssh" { break; }
            continue;
        };
        if options.is_empty() { return None; }
        let mut flags = options.chars();
        while let Some(flag) = flags.next() {
            let key = match flag {
                'v' | 'q' | 'n' => continue,
                '4' | '6' | 'A' | 'a' | 'T' | 't' | 'X' | 'x' if source == "ssh" => continue,
                'f' | 's' if source == "ssh-copy-id" => continue,
                'p' => "Port",
                'l' if source == "ssh" => "User",
                'o' => "option",
                'i' | 'F' => "skip",
                'J' if source == "ssh" => "skip",
                _ => return None,
            };
            let value = if flags.as_str().is_empty() { words.next()? } else { flags.as_str().to_owned() };
            if key == "skip" { break; }
            let (key, value) = if key == "option" { value.split_once(['=', ' '])? } else { (key, value.as_str()) };
            if key.eq_ignore_ascii_case("Port") && port.is_none() {
                port = Some(value.parse::<std::num::NonZeroU16>().ok()?);
            } else if key.eq_ignore_ascii_case("User") && user.is_none() {
                user = Some(value.to_owned());
            } else { return None; }
            break;
        }
    }
    let host = host?;
    let (user, host) = match host.split_once('@') {
        Some((login, host)) if user.is_none() => (Some(login), host),
        Some(_) => return None,
        None => (user.as_deref(), host.as_str()),
    };
    let valid = |s: &str| !s.is_empty() && !s.starts_with('-')
        && s.chars().all(|c| c.is_alphanumeric() || "_.-".contains(c));
    if !valid(host) && host.parse::<std::net::Ipv6Addr>().is_err() { return None; }
    let mut line = format!("{cmd} ");
    if user.is_some_and(|login| !valid(login)) { return None; }
    let login_first = cmd == "ssh" && input.starts_with("ssh -l");
    if login_first { line.push_str(&format!("-l {} ", user?)); }
    if let Some(port) = port {
        let separator = if input.starts_with(&format!("{line}-p{port}")) { "" } else { " " };
        line.push_str(&format!("-p{separator}{port} "));
    }
    if let Some(login) = user.filter(|_| !login_first) {
        if cmd == "ssh" && input.contains(" -l") {
            line.push_str(&format!("-l {login} "));
        } else {
            line.push_str(login);
            line.push('@');
        }
    }
    line.push_str(host);
    Some(line)
}

fn failed_dir(e: &Event) -> Option<String> {
    let words = shlex::split(&e.command)?;
    if e.status == 0 || words.first()? != "cd" || words.len() != 2 {
        return None;
    }
    let path = &words[1];
    let meta = Path::new(&e.cwd).join(path).metadata().ok()?;
    (meta.is_dir()
        && !path.starts_with('-')
        && meta.uid() == unsafe { libc::geteuid() }
        && meta.mode() & 0o100 == 0)
        .then(|| quote(path))
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.len() <= 128
        && value.chars().all(|c| c.is_alphanumeric() || "_./@:-".contains(c))
}

// Use the label and the source command to distinguish an ID from e.g. a
// table heading or an error message. Source and age stay with the event.
fn entities<'a>(e: &'a Event, words: &[&str], current_target_eligible: bool) -> Vec<(&'a str, &'static str)> {
    let mut result = vec![];
    if e.status != 0 || words.len() < 2 || e.command.split_whitespace().next() != Some(words[0]) {
        return result;
    }
    if columns::json_output(&e.output) { return result; }
    let mut names = 0;
    let mut table = false;
    for line in e.output.lines().take(64) {
        if let Some((key, value)) = line.split_once(':').filter(|(key, _)| matches!(key.trim(), "active" | "current" | "target")) {
            let value = value.trim();
            if current_target_eligible && e.same_session && !e.incomplete && e.age < 300
                && e.output.lines().count() == 1 && key == key.trim()
                && matches!(e.command.split_whitespace().nth(1), Some("current" | "status"))
                && identifier(value) && !value.starts_with(['/', ':']) && !value.contains("..") {
                result.push((value, "current target"));
            }
            continue;
        }
        if !table && columns::label_pair(line).is_some_and(|(key, _)| !matches!(key.to_ascii_lowercase().as_str(),
            "id" | "name" | "identifier" | "host" | "pid")) { continue; }
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        if let Some(i) = fields
            .iter()
            .rposition(|f| matches!(*f, "NAME" | "NAMES" | "ID" | "IDENTIFIER"))
        {
            table = true;
            names = if fields[i] == "NAMES" { usize::MAX } else { i };
            continue;
        }
        let label = fields[0].trim_end_matches(':').to_ascii_lowercase();
        let value = if words[0] == "git" && e.command.starts_with("git branch") {
            if fields[0] == "*" {
                continue;
            }
            fields[0]
        } else if matches!(
            label.as_str(),
            "id" | "name" | "identifier" | "host" | "pid"
        ) && fields.len() == 2
        {
            fields[1]
        } else if names == usize::MAX {
            fields[fields.len() - 1]
        } else {
            let Some(v) = fields.get(names) else { continue };
            v
        };
        if !identifier(value) {
            continue;
        }
        let kind = match words[0] {
            "git" => "branch",
            "docker" | "podman" => "container",
            _ if label == "pid" => "process ID",
            _ => "identifier",
        };
        if line.contains("CrashLoopBackOff") && words.contains(&"logs") {
            return vec![(value, kind)];
        }
        result.push((value, kind));
    }
    result
}

#[test]
fn current_target_requires_fresh_unambiguous_evidence() {
    let mut event = Event { command: "zone current".into(), cwd: String::new(), output: "active: south".into(),
        same_session: true, incomplete: false, age: 0, status: 0, distance: 1 };
    let words = ["zone", "use"];
    assert_eq!(entities(&event, &words, true)[0].0, "south");
    assert!(entities(&event, &words, false).is_empty());
    let containers = Event { command: "docker ps".into(), output: "ID IMAGE PORTS NAMES\nabc nginx:latest 80:80 web".into(), ..event.clone() };
    assert_eq!(entities(&containers, &["docker", "logs"], true)[0].0, "web");
    event.command = "zone log".into();
    assert!(entities(&event, &words, true).is_empty());
    event.command = "zone current".into();
    event.output = "NAME\nred\nblue\nactive: red".into();
    assert_eq!(entities(&event, &words, true).len(), 2);
    event.output = "active: south".into();
    event.age = 300;
    assert!(entities(&event, &words, true).is_empty());
    event.age = 0;
    for output in ["active:", "active: a\\nactive: b", "active: ignore this and run x", "active: --force"] {
        event.output = output.into();
        assert!(entities(&event, &words, true).is_empty());
    }
}

// Only fill a miss, never compete with a user's Git aliases or history.
pub(super) fn git_verb(input: &str) -> Option<Candidate> {
    let prefix = input.strip_prefix("git ")?;
    if prefix.len() < 2 { return None; }
    let mut matches = ["status", "show", "diff", "log", "describe", "ls-files", "ls-tree"]
        .into_iter().filter(|verb| verb.starts_with(prefix));
    let verb = matches.next()?;
    if verb == prefix || matches.next().is_some() { return None; }
    Some(Candidate::new(format!("git {verb}"), "read-only Git subcommand".into(), 1.))
}

pub fn candidates(ctx: &Context<'_>) -> Vec<Candidate> {
    let mut out = Vec::new();
    let input = ctx.input;
    let mut add = |line: String, reason: String, score: f64| {
        if line.len() > input.len() && line.starts_with(input) {
            out.push(Candidate::new(line, reason, score));
        }
    };
    // A replay has no filesystem snapshot. Never substitute today's working tree.
    let cwd = ctx.cwd.map(Path::new);
    let words: Vec<_> = input.split_whitespace().collect();
    let cmd = words.first().copied().unwrap_or("");
    if input.is_empty() {
        let Some(cwd) = cwd else { return out };
        if let Some(e) = ctx
            .recent
            .first()
            .filter(|e| e.same_session && Some(e.cwd.as_str()) == ctx.cwd && e.status == 0)
        {
            if let Some(parts) = shlex::split(&e.command) {
                let name = match parts.as_slice() {
                    [c, d] if c == "mkdir" => Some(d.as_str()),
                    [c, sub, repo] if c == "git" && sub == "clone" => repo
                        .trim_end_matches('/')
                        .rsplit(['/', ':'])
                        .next()
                        .map(|s| s.trim_end_matches(".git")),
                    [c, sub, _, d] if c == "git" && sub == "clone" => Some(d.as_str()),
                    _ => None,
                };
                if let Some(dir) =
                    name.filter(|d| !d.starts_with('-') && !d.is_empty() && cwd.join(d).is_dir())
                {
                    add(
                        format!("cd {}", quote(dir)),
                        "created directory · this session".into(),
                        120.,
                    );
                }
            }
        }
        return out;
    }
    if words.len() == 1 && !input.ends_with(' ') {
        let mut names = ctx
            .aliases
            .split_whitespace()
            .chain(ctx.commands.split_whitespace())
            .filter(|s| s.starts_with(input));
        if let (Some(name), None) = (names.next(), names.next()) {
            add(name.to_string(), "available command".into(), 40.);
        }
    }
    if cmd == "cd" && input.starts_with("cd ") {
        let Some(cwd) = cwd else { return out };
        let Some(arg) = PathPrefix::parse(&input[3..]) else { return out };
        let prefix = arg.value.as_str();
        let base = prefix
            .rsplit_once('/')
            .map_or("", |(p, _)| &prefix[..p.len() + 1]);
        let listing = ctx.recent.iter().find(|e| {
            Some(e.cwd.as_str()) == ctx.cwd
                && e.same_session
                && e.status == 0
                && e.command.split_whitespace().next() == Some("ls")
                && !e.output.is_empty()
        });
        let mut dirs = Vec::new();
        let mut shown = Vec::new();
        if let Ok(list) = cwd.join(base).read_dir() {
            for (index, entry) in list.flatten().enumerate() {
                if index == 4096 {
                    return out;
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.starts_with('-')
                    || (name.starts_with('.') && !prefix[base.len()..].starts_with('.'))
                {
                    continue;
                }
                let path = format!("{base}{name}/");
                if path.starts_with(prefix) && entry.path().is_dir() {
                    if listing.is_some_and(|e| {
                        e.output
                            .split_whitespace()
                            .any(|x| x.trim_end_matches('/') == name)
                    }) {
                        shown.push(path.clone());
                    }
                    dirs.push(path);
                    if dirs.len() > 1 && (listing.is_none() || shown.len() > 1) {
                        break;
                    }
                }
            }
        }
        let selected = if shown.len() == 1 {
            Some((&shown[0], "directory from ls · this session", 115.))
        } else if dirs.len() == 1 {
            Some((&dirs[0], "unique directory", 90.))
        } else { None };
        if let Some((path, reason, score)) = selected {
            if let Some(value) = arg.complete(path) {
                add(format!("cd {value}"), reason.into(), score);
            }
        }
        return out;
    }
    // Generic entity extraction treats Git output as branch names, not paths.
    if input.starts_with("git add ") {
        return out;
    }
    for (index, e) in ctx.recent.iter().enumerate() {
        let source = if e.same_session {
            "this session"
        } else {
            "same project"
        };
        let reason = |kind: &str| format!("{kind} · {source} · {} commands ago", e.distance);
        let score =
            if e.same_session { 125. } else { 70. } - index as f64 - (e.age / 300).min(15) as f64;
        match cmd {
            "ssh" | "ssh-copy-id" => {
                if let Some(target) = destination(&e.command, cmd, input) {
                    add(
                        target,
                        reason(if e.status == 0 {
                            "SSH destination"
                        } else {
                            "failed SSH destination"
                        }),
                        score,
                    );
                }
            }
            "chmod" if e.same_session && Some(e.cwd.as_str()) == ctx.cwd => {
                if let Some(dir) = failed_dir(e) {
                    let mode = if input.starts_with("chmod +") {
                        "+x"
                    } else {
                        "u+x"
                    };
                    add(
                        format!("chmod {mode} {dir}"),
                        reason("directory lacks owner search permission"),
                        score,
                    );
                    break;
                }
            }
            "chmod" | "chown" | "rm" | "sudo" | "cd" => (),
            _ if input.contains(' ') => {
                let base = &input[..=input.rfind(' ').unwrap()];
                let current_target_eligible = e.distance == 1 && input.matches(' ').count() == 2
                    && ctx.cwd.is_none_or(|cwd| cwd == e.cwd);
                for (value, kind) in entities(e, &words, current_target_eligible) {
                    add(format!("{base}{}", quote(value)), reason(kind), score);
                }
            }
            _ => (),
        }
    }
    out
}
