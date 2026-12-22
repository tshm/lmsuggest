use sha2::{Digest, Sha256};
use std::env;
use std::io::{self, BufRead, Read};
use std::os::unix::fs::FileTypeExt;
use std::process::{Command, Stdio};

fn snapshot(backend: &str, probe: bool) -> io::Result<String> {
    let missing = || io::Error::other("no readable local pane");
    let var = |key| {
        env::var(key)
            .ok()
            .filter(|v| !v.is_empty() && !v.starts_with('-'))
            .ok_or_else(missing)
    };
    let mut cmd = Command::new("timeout");
    // A newly launched GUI can still be starting its socket event loop.
    cmd.args(["-s", "KILL", if probe { "1" } else { "0.2" }])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    match backend {
        "tmux" => {
            cmd.args(["tmux", "capture-pane", "-pJ", "-S", "-96", "-t", &var("TMUX_PANE")?]);
        }
        "herdr" => {
            cmd.args(["herdr", "pane", "read", &var("HERDR_PANE_ID")?])
                .args(["--raw", "--source", "recent-unwrapped", "--lines", "128"]);
        }
        "hc" => {
            // Herdr Desktop: pin the local Core socket, not the CLI's default session.
            let socket = var("HC_TERMINAL_SOCKET")?;
            let id = var("HC_TERMINAL_ID")?;
            if !socket.starts_with('/')
                || !id.starts_with('t') || id.len() == 1
                || !id.bytes().all(|b| b.is_ascii_alphanumeric())
                || !std::fs::metadata(&socket)?.file_type().is_socket()
            {
                return Err(missing());
            }
            cmd.env("HC_SOCKET", socket).args(["hc", "read", &id, "--lines", "128"]);
        }
        "kitty" => {
            // Never send remote-control requests via the TTY or prompt for permission.
            let socket = var("KITTY_LISTEN_ON")?;
            let id = var("KITTY_WINDOW_ID")?;
            if !socket.starts_with("unix:") || !id.bytes().all(|b| b.is_ascii_digit()) {
                return Err(missing());
            }
            cmd.args(["kitten", "@", "--to", &socket, "--use-password", "never"])
                .args(["get-text", "--match", &format!("id:{id}")]);
        }
        "wezterm" => {
            var("WEZTERM_UNIX_SOCKET")?;
            cmd.args(["wezterm", "cli", "get-text", "--pane-id"])
                .args([&var("WEZTERM_PANE")?, "--start-line=-96"]);
        }
        _ => return Err(missing()),
    }
    if probe {
        return cmd
            .stdout(Stdio::null())
            .status()?
            .success()
            .then(String::new)
            .ok_or_else(missing);
    }
    let mut child = cmd.stdout(Stdio::piped()).spawn()?;
    let mut text = String::new();
    const LIMIT: usize = 256 * 1024;
    let read = child
        .stdout
        .take()
        .unwrap()
        .take((LIMIT + 1) as u64)
        .read_to_string(&mut text);
    if !child.wait()?.success() || read? > LIMIT {
        return Err(missing());
    }
    Ok(text)
}

// Keep only a fingerprint of the last few rows, ending at the submitted command.
// Earlier rows may scroll off, but a missing or repeated boundary is ambiguous.
fn boundary(screen: &str, command: &str) -> Option<String> {
    let command = command.trim_end();
    let screen = screen.trim_end();
    if command.is_empty() || !screen.ends_with(command) {
        return None;
    }
    let start = screen.rmatch_indices('\n').nth(2).map_or(0, |(pos, _)| pos + 1);
    let anchor = &screen[start..];
    if screen.find(anchor) != Some(start) {
        return None;
    }
    Some(format!("{}:{:x}", anchor.len(), Sha256::digest(anchor)))
}

fn output<'a>(screen: &'a str, boundary: &str) -> Option<&'a str> {
    let (size, digest) = boundary.split_once(':')?;
    let size = size.parse::<usize>().ok()?;
    let screen = screen.trim_end_matches(['\r', '\n']);
    let mut found = None;
    for pos in screen.match_indices('\n').map(|(i, _)| i).chain([screen.len()]) {
        let prefix = screen[..pos].trim_end_matches([' ', '\r']);
        let Some(start) = prefix.len().checked_sub(size) else {
            continue;
        };
        if start != 0 && prefix.as_bytes()[start - 1] != b'\n' {
            continue;
        }
        if format!("{:x}", Sha256::digest(&prefix[start..])) == digest {
            if found.is_some() {
                return None;
            }
            found = Some(&screen[pos..]);
        }
    }
    found?
        .strip_prefix('\n')
        .filter(|s| s.len() <= 8192 && !s.trim().is_empty())
}

pub fn run(args: &[String]) -> io::Result<()> {
    let backend = args.first().ok_or_else(|| io::Error::other("missing pane"))?;
    let screen = snapshot(backend, args.len() == 1)?;
    match &args[1..] {
        [action] if action == "begin" => {
            let command = io::stdin()
                .lock()
                .lines()
                .next()
                .transpose()?
                .unwrap_or_default();
            if let Some(mark) = boundary(&screen, &command) {
                print!("{mark}");
            }
        }
        [action, mark, sid, seq] if action == "end" || action == "end-read" => {
            if let Some(text) = output(&screen, mark) {
                crate::capture(sid, seq, text);
                // Hooks loaded before an in-place update don't redirect stdout.
                if action == "end-read" {
                    print!("ok");
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_rows_after_an_unambiguous_command() {
        let before = "private history\nfirst\nsecond\n$ inventory list\n\n";
        let mark = boundary(before, "inventory list").unwrap();
        let rows = "first\nsecond\n$ inventory list\n";
        assert_eq!(
            output(&format!("{rows}NAME\nworker-1\n\n"), &mark),
            Some("NAME\nworker-1")
        );
        assert_eq!(output(&format!("{rows}? report \n"), &mark), Some("? report "));
        assert_eq!(output(before, &mark), None);
        assert_eq!(output(&format!("{rows}    \n"), &mark), None);
        assert_eq!(output("other pane\n$ inventory list\nold data", &mark), None);
        assert_eq!(output(&format!("{rows}old\n{rows}new"), &mark), None);
        assert_eq!(boundary(&format!("{rows}old\n{rows}"), "inventory list"), None);
        assert_eq!(output(&format!("{rows}{}", "x".repeat(8193)), &mark), None);
        assert_eq!(boundary(before, "different command"), None);
    }
}
