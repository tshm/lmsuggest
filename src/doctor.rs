use crate::{check_dir, home, is_executable, model, shell_session, socket, PROTOCOL};
use std::env;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

// A missing socket is normal. A live but incompatible daemon is not a stopped one.
fn probe(sid: &str) -> io::Result<Option<(bool, bool, bool, (bool, bool))>> {
    let root = home();
    if !root.is_absolute() {
        return Err(io::Error::other("state path must be absolute"));
    }
    check_dir(&root)?;
    let mut conn = UnixStream::connect(socket())?;
    conn.set_read_timeout(Some(Duration::from_secs(1)))?;
    conn.set_write_timeout(Some(Duration::from_secs(1)))?;
    writeln!(conn, "protocol\ndoctor\t{sid}")?;
    conn.shutdown(std::net::Shutdown::Write)?;
    let mut lines = BufReader::new(conn.take(256)).lines();
    let version = lines.next().transpose()?.ok_or_else(|| io::Error::other("no daemon response"))?;
    if version != PROTOCOL {
        return Ok(None);
    }
    let Some(line) = lines.next() else { return Ok(None) };
    Ok(Some(serde_json::from_str(&line?)?))
}

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn row(component: &str, installed: &str, running: &str, enabled: &str) {
    println!("{component:<20} {installed:<10} {running:<8} {enabled}");
}

pub fn run() {
    let sid = shell_session().unwrap_or_default();
    let shell = if sid.is_empty() { String::new() } else { env::var("LMSUGGEST_DOCTOR").unwrap_or_default() };
    let fields: Vec<_> = shell.split(':').collect();
    let server = model::server_installed();
    let gguf = model::model_path().is_file();
    let (daemon, connected, llm, running) = match probe(&sid) {
        Ok(Some((connected, enabled, running, (invalid, failed)))) => {
            if invalid { println!("History import: skipped undecodable lines and their continuations."); }
            if failed { println!("History import: read error; import incomplete."); }
            ("yes", yes(connected), yes(enabled), yes(running))
        }
        Ok(None) => {
            eprintln!("Daemon does not support doctor. Run lmsuggest stop and open a new terminal.");
            ("yes", "unknown", "unknown", "unknown")
        }
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => {
            ("no", "no", yes(server && gguf), "no")
        }
        Err(e) => {
            eprintln!("Cannot query daemon: {e}");
            ("unknown", "unknown", "unknown", "unknown")
        }
    };

    row("component", "installed", "running", "enabled");
    row("lmsuggest", "yes", "yes", "-");
    row("daemon", "yes", daemon, yes(!sid.is_empty()));
    let zsh = yes(is_executable("zsh"));
    if let &[paused, track, backend, active, ref extra @ ..] = fields.as_slice() {
        let enabled = paused == "0";
        let live = |on| if enabled && on { connected } else { "no" };
        row("zsh integration", zsh, connected, yes(enabled));
        let (capture, cli) = match backend {
            "pty" => ("capture (pty)", None),
            "tmux" => ("capture (tmux)", Some("tmux")),
            "herdr" => ("capture (herdr)", Some("herdr")),
            "hc" => ("capture (herdr-core)", Some("hc")),
            "kitty" => ("capture (kitty)", Some("kitten")),
            "wezterm" => ("capture (wezterm)", Some("wezterm")),
            _ => ("capture", None),
        };
        let installed = cli.is_none_or(|cli| is_executable("timeout") && is_executable(cli));
        let last = match extra {
            [state @ ("ok" | "failed" | "no-output-or-boundary")] => *state,
            _ => "unmeasured",
        };
        row(capture, yes(installed), live(active == "1" && last != "failed"), yes(backend != "off"));
        if cli.is_some() {
            let startup = if active == "1" { "ok" } else { "failed" };
            println!("Native pane: startup={startup} last_read={last}");
        }
        row("stats", "yes", live(track == "1"), yes(track == "1"));
    } else {
        row("zsh integration", zsh, "no", "no");
        let disabled = env::var("LMSUGGEST_NO_PTY").as_deref() == Ok("1");
        row("capture", "yes", "no", if disabled { "no" } else { "-" });
        row("stats", "yes", "no", yes(env::var("LMSUGGEST_STATS").as_deref() == Ok("1")));
    }
    row("llama-server", yes(server), running, llm);
    row("GGUF model", yes(gguf), "-", llm);
    if sid.is_empty() {
        println!("Run lmsuggest doctor directly in an initialized Zsh to check shell settings.");
    } else if shell.starts_with("1:") {
        println!("Suggestions paused. Run lmsuggest-resume to resume.");
    }
    if daemon == "yes" && llm == "no" && server && gguf {
        println!("LLM installed but disabled in this daemon. Run lmsuggest stop and open a new terminal.");
    }
}
