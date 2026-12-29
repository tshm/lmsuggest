use std::path::Path;

#[derive(Clone, Copy)]
enum Input {
    File,
    Directory,
    Existing,
    Entry, // A dangling symlink is itself a valid operand for ls, rm, mv, etc.
}

impl Input {
    fn available(self, cwd: &str, arg: &str) -> bool {
        // Never expand shell syntax or execute a candidate to resolve a name.
        if arg == "-" || arg.starts_with(['~', '=']) || arg.contains(['*', '?', '[', '{', '(', '^']) {
            return true;
        }
        let path = Path::new(cwd).join(arg);
        match self {
            Self::File => path.metadata().is_ok_and(|m| !m.is_dir()),
            Self::Directory => path.is_dir(),
            Self::Existing => path.exists(),
            Self::Entry => path.symlink_metadata().is_ok(),
        }
    }
}

// Only classify commands with known local operands. The last two columns are
// short and long options that consume a value, not a positional path.
fn operands(cmd: &str) -> Option<(Input, &'static str, &'static [&'static str])> {
    use Input::*;
    Some(match cmd {
        "cat" | "rev" | "wc" | "zcat" | "bzcat" | "xzcat" | "md5sum" | "sha1sum"
        | "sha256sum" | "sha512sum" | "cksum" => (File, "", &[]),
        "tac" => (File, "s", &["separator"]),
        "head" => (File, "nc", &["lines", "bytes"]),
        "tail" => (File, "ncs", &["lines", "bytes", "sleep-interval", "pid", "max-unchanged-stats"]),
        "less" => (File, "bhjkoOpPtxz", &[]),
        "more" => (File, "n", &["lines"]),
        "bat" | "batcat" => (File, "lrmH", &["language", "line-range", "theme", "style", "color",
            "paging", "wrap", "tabs", "highlight-line", "map-syntax", "terminal-width"]),
        "sort" => (File, "kotST", &["key", "output", "field-separator", "buffer-size", "temporary-directory", "parallel"]),
        "uniq" => (File, "fsw", &["skip-fields", "skip-chars", "check-chars"]),
        "cut" => (File, "bcdf", &["bytes", "characters", "delimiter", "fields", "output-delimiter"]),
        "paste" => (File, "d", &["delimiters"]),
        "nl" => (File, "bdfhilnsw", &["body-numbering", "number-format", "number-width", "number-separator"]),
        "grep" | "egrep" | "fgrep" => (Existing, "ABCefmDd", &["after-context", "before-context",
            "context", "regexp", "file", "max-count", "include", "exclude", "exclude-dir", "devices", "directories"]),
        "rg" => (Existing, "ABCefmgtTMrEj", &["after-context", "before-context", "context", "regexp",
            "file", "max-count", "glob", "iglob", "type", "type-not", "color", "max-depth", "encoding",
            "replace", "threads", "max-columns", "max-filesize", "sort", "sortr"]),
        "sed" => (File, "ef", &["expression", "file"]),
        "awk" | "gawk" | "mawk" => (File, "Fvef", &["field-separator", "assign", "source", "file"]),
        "jq" => (File, "fL", &["from-file", "indent"]),
        "diff" => (Existing, "CUIFLxX", &["label", "exclude", "exclude-from", "ignore-matching-lines"]),
        "cmp" => (File, "in", &["ignore-initial", "bytes"]),
        "cd" | "pushd" | "rmdir" => (Directory, "", &[]),
        "ls" | "dir" | "vdir" => (Entry, "ITw", &["ignore", "tabsize", "width", "block-size",
            "format", "hide", "sort", "time", "time-style", "quoting-style"]),
        "du" => (Entry, "dBX", &["max-depth", "block-size", "exclude", "exclude-from", "threshold"]),
        "stat" => (Entry, "c", &["format", "printf"]),
        "file" => (Entry, "FfmeP", &["separator", "files-from", "magic-file", "exclude", "parameter"]),
        "tree" => (Existing, "LPIo", &["filelimit", "charset", "sort"]),
        "find" => (Entry, "", &[]),
        "rm" | "unlink" | "readlink" => (Entry, "", &[]),
        "cp" | "mv" => (Entry, "tS", &["target-directory", "suffix"]),
        "unzip" => (File, "Pd", &[]),
        _ => return None,
    })
}

// Handle -n 5, -qn5, --lines 5 and --lines=5 without splitting the whole line.
fn option<'a>(arg: &'a str, short: &str, long: &[&str]) -> Option<(&'a str, Option<&'a str>)> {
    if let Some(flag) = arg.strip_prefix("--") {
        let (name, value) = flag.split_once('=').map_or((flag, None), |(k, v)| (k, Some(v)));
        return long.contains(&name).then_some((name, value));
    }
    let i = arg.find(|c| short.contains(c))?;
    let (name, value) = arg[i..].split_at(1); // ASCII option letters only
    Some((name, (!value.is_empty()).then_some(value)))
}

// Only unwrap options that preserve the command and working directory. For
// example, `command -v`, `env -C` and `sudo -D` cannot use the shell's cwd.
fn wrapped_command(wrapper: &str, args: &mut shlex::Shlex<'_>) -> Option<String> {
    let (flags, short, long): (_, _, &[&str]) = match wrapper {
        "command" => ("p", "", &[]),
        "env" => ("iv0", "u", &["unset"]),
        "sudo" => ("ABbEHknPS", "ugpCTrt", &["user", "group", "prompt", "close-from", "command-timeout", "role", "type"]),
        "time" => ("apv", "fo", &["format", "output"]),
        _ => return None,
    };
    let mut options = true;
    while let Some(word) = args.next() {
        if options && word == "--" {
            options = false;
        } else if options && word.starts_with('-') {
            if matches!((wrapper, word.as_str()), ("env", "-" | "--ignore-environment")
                | ("sudo", "--non-interactive" | "--preserve-env") | ("time", "--verbose" | "--portability")) {
                continue;
            }
            if !word.starts_with("--") {
                let rest = word[1..].trim_start_matches(|c| flags.contains(c));
                if rest.is_empty() && word != "-" { continue; }
                if !rest.starts_with(|c| short.contains(c)) { return None; }
            }
            let (_, attached) = option(&word, short, long)?;
            if attached.is_none() { args.next()?; }
        } else if matches!(wrapper, "env" | "sudo") && word.contains('=') {
            options = false;
        } else {
            return Some(word);
        }
    }
    None
}

pub(super) fn available_inputs(line: &str, cwd: &str) -> bool {
    let Some((program, rest)) = line.split_once(' ') else { return true };
    let mut args = shlex::Shlex::new(rest);
    let mut cmd = program.rsplit('/').next().unwrap();
    let mut wrapped;
    while matches!(cmd, "command" | "sudo" | "env" | "time") {
        let Some(word) = wrapped_command(cmd, &mut args) else { return true };
        wrapped = word;
        cmd = wrapped.rsplit('/').next().unwrap();
    }
    if cmd == "tar" {
        // Only the archive for list/extract is a local input, not its members.
        let Some(flags) = args.next() else { return true };
        return flags.starts_with("--") || !flags.ends_with('f') || !flags.contains(['t', 'x'])
            || args.next().is_none_or(|path| path.contains(':') || Input::File.available(cwd, &path));
    }
    let Some((kind, short, long)) = operands(cmd) else { return true };
    let awk = matches!(cmd, "awk" | "gawk" | "mawk");
    let pattern = awk || matches!(cmd, "grep" | "egrep" | "fgrep" | "rg" | "sed" | "jq");
    let mut need_pattern = pattern;
    let mut options = true;
    let copy = matches!(cmd, "cp" | "mv");
    let mut target_dir = false;
    let mut parents = false;
    let mut pending = None;
    let mut count = 0;
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
            continue;
        }
        if cmd == "find" && (arg.starts_with('-') || arg == "(") {
            if matches!(arg.as_str(), "-H" | "-L" | "-P") { continue; }
            break; // The rest is a find expression, not search roots.
        }
        if options && matches!(cmd, "less" | "more" | "cd" | "pushd") && arg.starts_with('+') {
            continue;
        }
        if options && arg.starts_with('-') && arg != "-" {
            if cmd == "cp" && arg == "--parents" { parents = true; }
            if cmd == "tail" && matches!(arg.as_str(), "-F" | "--retry") { return true; }
            if cmd == "rg" && arg == "--files" { need_pattern = false; }
            if cmd == "jq" && matches!(arg.as_str(), "--arg" | "--argjson" | "--slurpfile" | "--rawfile") {
                let Some(value) = args.nth(1) else { break }; // NAME followed by a value or filename
                if matches!(arg.as_str(), "--slurpfile" | "--rawfile") && !Input::File.available(cwd, &value) {
                    return false;
                }
                continue;
            }
            let Some((name, attached)) = option(&arg, short, long) else { continue };
            let next = if attached.is_none() { args.next() } else { None };
            let Some(value) = attached.or(next.as_deref()) else { break };
            match name {
                "t" | "target-directory" if copy => {
                    if !Input::Directory.available(cwd, value) { return false; }
                    target_dir = true;
                }
                "e" | "expression" | "regexp" | "source" if pattern => need_pattern = false,
                "f" | "file" | "from-file" if pattern => {
                    if !Input::File.available(cwd, value) { return false; }
                    need_pattern = false;
                }
                _ => (),
            }
            continue;
        }
        if need_pattern {
            need_pattern = false;
            continue;
        }
        if awk && arg.contains('=') { continue; }
        count += 1;
        if matches!(cmd, "uniq" | "unzip") || cmd == "cmp" && count == 2 {
            return kind.available(cwd, &arg);
        }
        if copy || cmd == "cd" {
            // Delay one operand: cp/mv can create the last path, and Zsh's
            // `cd old new` substitutes text in $PWD instead of taking paths.
            let Some(previous) = pending.replace(arg) else { continue };
            if cmd == "cd" { return true; }
            if !kind.available(cwd, &previous) { return false; }
        } else if !kind.available(cwd, &arg) {
            return false;
        }
    }
    let Some(last) = pending else { return true };
    if copy && !target_dir && count >= 2 {
        return (!parents && count == 2) || Input::Directory.available(cwd, &last);
    }
    kind.available(cwd, &last)
}
