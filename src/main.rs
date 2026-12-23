mod daemon;
mod doctor;
mod help;
mod model;
mod pane;
mod predict;
mod pty;
mod store;

use std::env;
use std::fs::{self, DirBuilder, File};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{DirBuilderExt, MetadataExt},
    net::UnixStream,
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct Event {
    pub command: String,
    pub cwd: String,
    pub status: i32,
    pub output: String,
    pub incomplete: bool,
    pub age: u64,
    pub same_session: bool,
    pub distance: usize,
}

pub struct Context<'a> {
    pub input: &'a str,
    pub cwd: Option<&'a str>,
    pub recent: &'a [Event],
    pub aliases: &'a str,
    pub commands: &'a str,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub line: String,
    pub rank: store::Rank,
}

impl Candidate {
    fn sourced(mut self, source: store::Source) -> Self {
        self.rank.source = source;
        self
    }

    fn new(line: String, reason: String, score: f64) -> Self {
        Self {
            line,
            rank: store::Rank::new(reason, score),
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn home() -> PathBuf {
    if let Some(dir) = env::var_os("LMSUGGEST_HOME") {
        return dir.into();
    }
    env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").expect("HOME not set")).join(".local/state")
        })
        .join("lmsuggest")
}

fn socket() -> PathBuf {
    home().join("daemon.sock")
}

fn private_dir() -> io::Result<()> {
    let root = home();
    if !root.is_absolute() {
        return Err(io::Error::other("state path must be absolute"));
    }
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&root)?;
    check_dir(&root)
}

fn check_dir(root: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "state directory must be private (chmod 700)",
        ));
    }
    Ok(())
}

fn is_executable(name: impl AsRef<Path>) -> bool {
    let name = name.as_ref();
    let executable = |path: &Path| {
        path.is_file() && std::ffi::CString::new(path.as_os_str().as_bytes())
            .is_ok_and(|p| unsafe { libc::access(p.as_ptr(), libc::X_OK) == 0 })
    };
    if name.as_os_str().as_bytes().contains(&b'/') {
        return executable(name);
    }
    env::var_os("PATH").is_some_and(|paths| env::split_paths(&paths).any(|p| executable(&p.join(name))))
}

// A nested process must not inherit access to the parent shell's prediction.
fn shell_session() -> Option<String> {
    let sid = env::var("LMSUGGEST_SESSION").ok()?;
    (sid.starts_with(&format!("{}-", unsafe { libc::getppid() }))
        && sid.bytes().all(|b| b.is_ascii_digit() || b == b'-')).then_some(sid)
}

const SHELL_OPERATORS: [char; 9] = [';', '&', '|', '`', '$', '<', '>', '!', '\\'];

fn sensitive(line: &str) -> bool {
    static SECRET: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)(password|passwd|passphrase|private.key|secret|token|credential|authorization|bearer |api[-_]?key|://[^/ ]+:[^/ ]+@|\b(?:ghp_|sk-)[a-z0-9]{12}|^\s*(?:export|env|printenv|set|read|history|fc|lmsuggest[-\s])(?:\s|$)|^\w+=)"
    ).unwrap()
    });
    line.is_empty()
        || line.len() > 4096
        || line.starts_with(char::is_whitespace)
        || line.chars().any(char::is_control)
        || SECRET.is_match(line)
}

// Both capture paths send output separately from the ZLE input socket.
fn capture(sid: &str, seq: &str, text: &str) {
    if let Ok(mut stream) = UnixStream::connect(socket()) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(20)));
        let _ = writeln!(
            stream,
            "capture\t{sid}\t{seq}\t{}",
            serde_json::to_string(text).unwrap()
        );
    }
}

const PROTOCOL: &str = "hello-v20";
const SSH_TOOLS: &[&str] = &["ssh", "ssh-copy-id", "mosh", "scp", "sftp"];

fn lock_until_ready(file: &File) -> io::Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::Error(err)) => return Err(err),
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "daemon lock timeout"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn start() -> io::Result<()> {
    private_dir()?;
    let lock = File::create(home().join("startup.lock"))?;
    lock_until_ready(&lock)?;
    if let Ok(mut conn) = UnixStream::connect(socket()) {
        conn.set_read_timeout(Some(Duration::from_secs(1)))?;
        writeln!(conn, "protocol")?;
        // Older daemons ignore unknown messages and close on EOF.
        conn.shutdown(std::net::Shutdown::Write)?;
        let mut version = String::new();
        BufReader::new(conn).read_line(&mut version)?;
        if version.trim() == PROTOCOL {
            return Ok(());
        }
        let mut old = UnixStream::connect(socket())?;
        old.set_read_timeout(Some(Duration::from_secs(3)))?;
        writeln!(old, "stop")?;
        let mut reply = String::new();
        BufReader::new(old).read_line(&mut reply)?;
        if reply != "ok\n" {
            return Err(io::Error::other("cannot stop incompatible daemon"));
        }
        lock_until_ready(&File::open(home().join("daemon.lock"))?)?;
    }
    let mut child = Command::new(env::current_exe()?)
        .arg("daemon")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    for _ in 0..100 {
        if UnixStream::connect(socket()).is_ok() {
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(io::Error::other("daemon failed to start"))
}

fn run() -> Result<i32, Box<dyn std::error::Error + Send + Sync>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let is_help = |s: &str| matches!(s, "--help" | "-h");
    if args.is_empty() || (args.len() == 1 && is_help(&args[0])) {
        help::overview();
        return Ok(0);
    }
    let cmd = args[0].as_str();
    if args.len() == 2 && is_help(&args[1]) {
        help::detail(cmd)?;
        return Ok(0);
    }
    match cmd {
        "init" if args[1..] != ["zsh"] => return Err("usage: lmsuggest init zsh".into()),
        "pane" if !matches!(&args[1..], [_])
            && !matches!(&args[1..], [_, action] if action == "begin")
            && !matches!(&args[1..], [_, action, _, _, _] if action == "end" || action == "end-read") =>
            return Err("usage: lmsuggest pane BACKEND [begin | end MARK SESSION SEQ]".into()),
        "stats" if args[1..].iter().enumerate().all(|(i, flag)| {
            matches!(flag.as_str(), "--periods" | "--config" | "--coverage") && !args[1..i+1].contains(flag)
        }) => {}
        "stats" if args[1..] == ["--lookahead"] => {
            let mut conn = UnixStream::connect(socket())?;
            conn.set_read_timeout(Some(Duration::from_secs(3)))?;
            writeln!(conn, "lookahead-stats")?;
            conn.shutdown(std::net::Shutdown::Write)?;
            if io::copy(&mut conn, &mut io::stdout())? == 0 {
                return Err("lookahead stats unavailable; restart the daemon".into());
            }
            return Ok(0);
        }
        "init" | "pane" | "eval" | "adapter" | "learn" => {}
        _ if args.len() != 1 => return Err(help::usage_error(cmd).into()),
        _ => {}
    }
    match cmd {
        "init" => {
            let script = include_str!("init.zsh").replace("@SSH_TOOLS@", &SSH_TOOLS.join("|"));
            let (before, after) = script.split_once("@PROTOCOL@").unwrap();
            print!("{before}{PROTOCOL}{after}")
        }
        "pane" => pane::run(&args[1..])?,
        "wrap" => {
            return Ok(pty::run().unwrap_or_else(|err| {
                eprintln!("lmsuggest: {err}");
                125
            }))
        }
        "start" => {
            start()?;
            println!("{}", socket().display());
        }
        "daemon" => {
            private_dir()?;
            daemon::serve(false)?;
        }
        "probe-daemon" => {
            private_dir()?;
            daemon::serve(true)?;
        }
        "update" | "install-llm" => {
            return Err(Command::new("sh")
                .args(["-c", include_str!("../install.sh"), "lmsuggest"])
                .arg(format!("--{cmd}"))
                .arg(env::current_exe()?)
                .exec()
                .into());
        }
        "download" => {
            private_dir()?;
            model::download()?;
        }
        "eval" => daemon::replay::run(&args[1..])?,
        "doctor" => doctor::run(),
        "why" => {
            let sid = shell_session()
                .ok_or("run lmsuggest why directly in an initialized Zsh session")?;
            let mut conn = UnixStream::connect(socket())?;
            conn.set_read_timeout(Some(Duration::from_secs(3)))?;
            writeln!(conn, "why\t{sid}")?;
            conn.shutdown(std::net::Shutdown::Write)?;
            io::copy(&mut conn, &mut io::stdout())?;
        }
        "patterns" | "forget-patterns" => {
            let cwd = env::current_dir()?;
            let cwd = cwd.to_str().filter(|s| !s.chars().any(char::is_control)).ok_or("invalid directory")?;
            let mut conn = UnixStream::connect(socket())?;
            conn.set_read_timeout(Some(Duration::from_secs(3)))?;
            writeln!(conn, "{cmd}\t{cwd}")?;
            conn.shutdown(std::net::Shutdown::Write)?;
            if cmd == "patterns" {
                io::copy(&mut conn, &mut io::stdout())?;
            } else {
                use io::Read;
                let mut reply = Vec::new();
                match conn.take(4).read_to_end(&mut reply) {
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) =>
                        return Err("forget-patterns: timed out waiting for confirmation".into()),
                    Err(e) => return Err(e.into()),
                    Ok(0) => return Err("forget-patterns: no response from daemon".into()),
                    Ok(_) if reply != b"ok\n" => return Err("forget-patterns: invalid daemon response".into()),
                    Ok(_) => println!("ok"),
                }
            }
        }
        "stats" => {
            private_dir()?;
            let db = store::Store::open(&home().join("history.sqlite3"))?;
            print!("{}", match args.get(1).map(String::as_str) {
                _ if args.iter().any(|a| a == "--coverage") =>
                    db.coverage(args.iter().any(|a| a == "--periods"), args.iter().any(|a| a == "--config"))?,
                Some("--periods") if args.len() == 2 => db.periods()?,
                Some("--config" | "--periods") => db.configs(args.len() == 3)?,
                _ => db.stats()?,
            });
        }
        "check-llm" => {
            start()?;
            let mut conn = UnixStream::connect(socket())?;
            conn.set_read_timeout(Some(Duration::from_secs(65)))?;
            writeln!(conn, "check-llm")?;
            conn.shutdown(std::net::Shutdown::Write)?;
            let mut response = String::new();
            if BufReader::new(conn).read_line(&mut response)? == 0 {
                return Err("no response; run lmsuggest stop and retry check-llm".into());
            }
            if !response.starts_with("LLM OK:") {
                return Err(response.trim_end().into());
            }
            print!("{response}");
        }
        "adapter" => {
            let action = match &args[1..] {
                [a] if matches!(a.as_str(), "list" | "disable" | "rollback") => a,
                [a, id] if a == "use" && id.parse::<i64>().is_ok_and(|n| n > 0) => id,
                _ => return Err(help::ADAPTER.into()),
            };
            start()?;
            let mut conn = UnixStream::connect(socket())?;
            conn.set_read_timeout(Some(Duration::from_secs(120)))?;
            writeln!(conn, "adapter\t{action}")?;
            conn.shutdown(std::net::Shutdown::Write)?;
            let mut reply = String::new();
            io::Read::read_to_string(&mut conn, &mut reply)?;
            if reply.is_empty() { return Err("adapter request failed".into()); }
            if reply.starts_with("error:") { return Err(reply.trim_end().into()); }
            print!("{reply}");
        }
        "learn" => {
            if args.len() != 3 || !matches!(args[1].as_str(), "lora" | "preferences" | "patterns") || !matches!(args[2].as_str(), "on" | "off") {
                return Err(help::LEARN.into());
            }
            start()?;
            let mut conn = UnixStream::connect(socket())?;
            conn.set_read_timeout(Some(Duration::from_secs(5)))?;
            writeln!(conn, "learn\t{}\t{}", args[1], args[2])?;
            let mut reply = String::new();
            BufReader::new(conn).read_line(&mut reply)?;
            if reply != "ok\n" { return Err("consent change failed".into()); }
        }
        "clear" | "stop" => {
            if cmd == "clear" {
                start()?;
            }
            let mut conn = match UnixStream::connect(socket()) {
                Err(err) if cmd == "stop" && matches!(err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => return Ok(0),
                result => result?,
            };
            conn.set_read_timeout(Some(Duration::from_secs(3)))?;
            writeln!(conn, "{cmd}")?;
            let mut response = String::new();
            BufReader::new(conn).read_line(&mut response)?;
            if response != "ok\n" {
                return Err("daemon request failed".into());
            }
            if cmd == "stop" {
                lock_until_ready(&File::open(home().join("daemon.lock"))?)?;
            }
        }
        _ => return Err("usage: lmsuggest COMMAND [ARGS] (see lmsuggest --help)".into()),
    }
    Ok(0)
}

fn main() {
    std::process::exit(run().unwrap_or_else(|err| {
        eprintln!("lmsuggest: {err}");
        1
    }));
}
