use super::{Candidate, Context, Event};

// A diagnostic supplies one operand, never a command line. Ambiguity in a
// recognized recovery slot must not fall back to a stale argument or the model.
fn unique<'a>(mut values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

fn executable(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.len() <= 128
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

pub(crate) fn candidates(event: &Event, ctx: &Context<'_>) -> Option<Vec<Candidate>> {
    if !event.same_session || event.age >= 300 || ctx.cwd.is_some_and(|cwd| cwd != event.cwd)
        || event.output.is_empty() || event.command.contains(crate::SHELL_OPERATORS) { return None; }
    let input = ctx.input;
    let tool = event.command.split_whitespace().next()?;
    let output = event.output.as_str();
    let offer = |head: &str, value: Option<&str>| {
        let Some(value) = value.filter(|_| !event.incomplete) else { return Some(vec![]) };
        let line = format!("{head}{value}");
        if !line.starts_with(input) || line == input { return None; }
        Some(vec![Candidate::new(line, "failure diagnostic · this session · 1 command ago".into(), 125.)])
    };
    if let Some(head) = ["which ", "command -v "].into_iter().find(|h| input.starts_with(h)) {
        if tool == "make" && output.contains(": No such file or directory") {
            if event.command.split_whitespace().skip(1).any(|arg| arg.starts_with("-f") ||
                arg.starts_with("--file") || arg.starts_with("--makefile")) { return Some(vec![]); }
            let names = output.lines().filter_map(|line| line.strip_prefix("make: ")?.strip_suffix(": No such file or directory"));
            return offer(head, unique(names).filter(|name| executable(name)
                && !name.ends_with(".mk") && !name.eq_ignore_ascii_case("makefile")));
        }
        if let Some(name) = output.strip_prefix("zsh: command not found: ") {
            return offer(head, (name == tool && executable(name)).then_some(name));
        }
    }
    if tool == "cargo" && input.starts_with("cargo ") && output.starts_with("error: no such command: `") {
        if input["cargo ".len()..].contains(' ') { return None; }
        let mut errors = output.lines().filter_map(|s| s.strip_prefix("error: no such command: `")?.strip_suffix('`'));
        let failed = event.command.strip_prefix("cargo ")?;
        if errors.next() != Some(failed) || errors.next().is_some() { return Some(vec![]); }
        let hints = output.lines().filter_map(|line| line.trim().strip_prefix("help: a command with a similar name exists: `")?.strip_suffix('`'));
        let verb = unique(hints).filter(|v| matches!(*v, "check" | "test" | "build" | "clippy" | "doc" | "tree" | "bench" | "help"));
        return offer("cargo ", verb);
    }
    const MISSING: &str = "ModuleNotFoundError: No module named '";
    if matches!(tool, "python" | "python3") && output.contains(MISSING) {
        let pip = input.strip_prefix(tool)?.strip_prefix(" -m pip ")?;
        let Some(action) = ["show ", "install "].into_iter().find(|op| pip.starts_with(op)) else {
            return ("install ".starts_with(pip) || "show ".starts_with(pip)).then(Vec::new);
        };
        if pip[action.len()..].contains(' ') { return None; }
        let names = output.lines().filter_map(|s| s.strip_prefix(MISSING)?.strip_suffix('\''));
        // Import names are not generally distribution names (e.g. PIL, yaml).
        let package = unique(names).filter(|name| matches!(*name, "httpx" | "pytest" | "requests" | "numpy" | "pandas" | "flask" | "scipy"));
        return offer(&format!("{tool} -m pip {action}"), package);
    }
    None
}
