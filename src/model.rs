use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NAME: &str = "lxask-round4-Q4_K_M.gguf";
const SHA256: &str = "023ee206403c7fc96a9be13e1aec761dd798d73c6d2f876a6c09c392dbf9cbc5";
pub fn model_path() -> PathBuf {
    std::env::var_os("LMSUGGEST_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::home().join(NAME))
}
fn executable() -> PathBuf {
    std::env::var_os("LMSUGGEST_LLAMA_SERVER")
        .map(PathBuf::from)
        .unwrap_or_else(|| "llama-server".into())
}

pub fn server_installed() -> bool {
    crate::is_executable(&executable())
}

#[derive(Clone, Default)]
pub struct Server {
    child: Arc<Mutex<Option<Child>>>,
}

impl Server {
    // The daemon can check the child without queueing behind a long inference.
    pub fn running(&self) -> io::Result<bool> {
        match self.child.lock().unwrap().as_mut() {
            Some(child) => Ok(child.try_wait()?.is_none()),
            None => Ok(false),
        }
    }
}

pub struct Model {
    server: Server,
    socket: PathBuf,
}
impl Model {
    pub fn new(server: Server) -> Self {
        Self {
            server,
            socket: crate::home().join(format!("model-{}.sock", std::process::id())),
        }
    }
    fn start(&mut self) -> io::Result<()> {
        if self.server.running()? {
            return Ok(());
        }
        crate::private_dir()?;
        self.unload();
        // Do not expose even a loopback TCP API or put prompts in argv.
        let mut cmd = Command::new(executable());
        cmd.arg("--model")
            .arg(model_path())
            .arg("--host")
            .arg(&self.socket)
            .args(["--ctx-size", "2048", "--parallel", "1", "--no-warmup"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        *self.server.child.lock().unwrap() = Some(cmd.spawn()?);
        Ok(())
    }
    pub fn generate(
        &mut self,
        mut prompt: String,
        input: &str,
        cancelled: &AtomicBool,
    ) -> io::Result<String> {
        if cancelled.load(Ordering::Acquire) || input.contains(crate::SHELL_OPERATORS) {
            return Ok(String::new());
        }
        self.start()?;
        let deadline = Instant::now() + Duration::from_secs(60);
        // Prefilling a partial word changes its tokenization and hurts exact matches.
        let prefix = if input.ends_with(' ') {
            input.trim_end()
        } else {
            ""
        };
        prompt.push_str(prefix);
        let data = json!({
            "prompt": prompt, "cache_prompt": true, "n_predict": 64, "temperature": 0,
            "stop": ["\n", "<|im_end|>", ";", "&", "|", "`", "$", "<", ">", "!", "\\"]
        })
        .to_string();
        while Instant::now() < deadline {
            if cancelled.load(Ordering::Acquire) {
                return Ok(String::new());
            }
            if let Some(status) = self.server.child.lock().unwrap().as_mut().unwrap().try_wait()? {
                return Err(io::Error::other(format!("llama-server exited: {status}")));
            }
            if let Ok(mut stream) = UnixStream::connect(&self.socket) {
                stream.set_read_timeout(Some(Duration::from_millis(50)))?;
                stream.set_write_timeout(Some(Duration::from_secs(1)))?;
                write!(stream,"POST /completion HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",data.len(),data)?;
                let mut response = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    if cancelled.load(Ordering::Acquire) {
                        return Ok(String::new());
                    }
                    if Instant::now() >= deadline || response.len() > 1024 * 1024 {
                        return Err(io::Error::other("inference limit exceeded"));
                    }
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => response.extend_from_slice(&buf[..n]),
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::WouldBlock
                                    | io::ErrorKind::TimedOut
                                    | io::ErrorKind::Interrupted
                            ) =>
                        {
                            continue
                        }
                        Err(e) => return Err(e),
                    }
                }
                let response = String::from_utf8_lossy(&response);
                let (headers, body) = response
                    .split_once("\r\n\r\n")
                    .ok_or_else(|| io::Error::other("invalid llama-server response"))?;
                let code = headers.split_whitespace().nth(1);
                if code == Some("200") {
                    return completion(prefix, &serde_json::from_str(body)?);
                }
                if code != Some("503") {
                    return Err(io::Error::other(format!("llama-server HTTP {code:?}")));
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        self.unload();
        Err(io::Error::other("llama-server did not become ready"))
    }
    pub fn unload(&mut self) {
        let child = self.server.child.lock().unwrap().take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_file(&self.socket);
    }
}
fn completion(prefix: &str, response: &Value) -> io::Result<String> {
    let suffix = response["content"]
        .as_str()
        .ok_or_else(|| io::Error::other("no completion"))?
        .trim_end();
    // A cutoff at an operator or token limit is not a complete command.
    let finished = match response["stop_type"].as_str() {
        Some("eos") => true,
        Some("word") => matches!(
            response["stopping_word"].as_str(),
            Some("\n" | "<|im_end|>")
        ),
        _ => false,
    };
    if !finished
        || response["truncated"] == true
        || suffix.is_empty()
        || suffix.trim_start() == "NONE"
    {
        return Ok(String::new());
    }
    Ok(format!("{prefix}{suffix}"))
}

#[test]
fn server_status_tracks_child_exit_without_restarting_it() {
    let server = Server::default();
    let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
    let input = child.stdin.take();
    *server.child.lock().unwrap() = Some(child);
    assert!(server.running().unwrap());
    drop(input);
    let mut guard = server.child.lock().unwrap();
    guard.as_mut().unwrap().wait().unwrap();
    drop(guard);
    assert!(!server.running().unwrap());
}

#[test]
fn complete_only_intact_lines() {
    let reply = |content: &str, stop: &str, word: &str| {
        completion(
            "git switch",
            &json!({
                "content": content, "stop_type": stop, "stopping_word": word
            }),
        )
        .unwrap()
    };
    assert_eq!(reply(" feature/x", "word", "\n"), "git switch feature/x");
    assert_eq!(reply(" feature/x", "word", ";"), "");
    assert_eq!(reply(" feature/x", "word", ""), "");
    assert_eq!(reply(" feature/x", "eos", ""), "git switch feature/x");
    assert_eq!(reply(" featu", "limit", ""), "");
    assert_eq!(reply(" NONE", "eos", ""), "");
}

impl Drop for Model {
    fn drop(&mut self) {
        self.unload();
    }
}

pub fn download() -> io::Result<()> {
    let target = crate::home().join(NAME);
    let part = target.with_extension("gguf.part");
    let lock = File::create(crate::home().join("download.lock"))?;
    lock.try_lock()
        .map_err(|_| io::Error::other("download already running"))?;
    let url = format!("https://huggingface.co/arxhr007/lxask/resolve/main/{NAME}");
    let status = Command::new("curl")
        .args(["-q", "--proto", "=https", "-fL", "--continue-at", "-", "-o"])
        .arg(&part)
        .arg(url)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("download interrupted; rerun to resume"));
    }
    let mut hash = Sha256::new();
    io::copy(&mut File::open(&part)?, &mut hash)?;
    if format!("{:x}", hash.finalize()) != SHA256 {
        fs::remove_file(part)?;
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "lxask model checksum mismatch",
        ));
    }
    fs::rename(part, target)
}
