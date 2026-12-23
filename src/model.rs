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

const NAME: &str = "terllm-v5-q4_k_m.gguf";
const SHA256: &str = "e9cf11a99695027566b38b85945d42e05917c25182ab028f0efbaa622d61df97";

pub fn terllm() -> bool {
    // User-supplied ChatML models keep their existing prompt and decoding.
    static TERLLM: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        model_path().file_name().is_some_and(|name| name.as_encoded_bytes().starts_with(b"terllm-"))
    });
    *TERLLM
}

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
    loaded: Option<fs::Metadata>,
    socket: PathBuf,
}
impl Model {
    pub fn new(server: Server) -> Self {
        Self {
            server,
            loaded: None,
            socket: crate::home().join(format!("model-{}.sock", std::process::id())),
        }
    }
    // Identify the file loaded by this server, not a later replacement at
    // the same path. No filename, model contents or path enter the database.
    pub fn stats_id(&self) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;
        let m = self.loaded.as_ref()?;
        let digest = Sha256::new().chain_update(m.dev().to_le_bytes())
            .chain_update(m.ino().to_le_bytes()).chain_update(m.len().to_le_bytes())
            .chain_update(m.mtime().to_le_bytes()).chain_update(m.mtime_nsec().to_le_bytes()).finalize();
        Some(u64::from_le_bytes(digest[..8].try_into().unwrap()))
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
        self.loaded = model_path().metadata().ok();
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
        let prefix = if terllm() {
            input
        } else if input.ends_with(' ') {
            input.trim_end()
        } else {
            ""
        };
        prompt.push_str(prefix);
        let data = json!({
            "prompt": prompt, "cache_prompt": true, "n_predict": 64, "temperature": 0,
            "n_probs": if terllm() { 1 } else { 0 },
            "stop": ["\n", if terllm() { "<|end|>" } else { "<|im_end|>" }, ";", "&", "|", "`", "$", "<", ">", "!", "\\"]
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
                    return completion(prefix, &serde_json::from_str(body)?, terllm());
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
fn confident_prefix<'a>(text: &'a str, response: &Value) -> io::Result<&'a str> {
    let invalid = || io::Error::other("terllm requires llama-server token logprobs and bytes");
    let mut end = 0;
    for token in response["completion_probabilities"].as_array().ok_or_else(invalid)? {
        if end == text.len() { break; }
        let bytes = token["bytes"].as_array().ok_or_else(invalid)?;
        if token["logprob"].as_f64().ok_or_else(invalid)? < 0.8_f64.ln() {
            // Never accept half a word or part of a UTF-8 character.
            if text.as_bytes()[end] != b' ' && !text.as_bytes()[..end].ends_with(b" ") {
                end = text.as_bytes()[..end].iter().rposition(|&b| b == b' ').unwrap_or(0);
            }
            break;
        }
        end += bytes.len();
        if end > text.len() { return Err(invalid()); }
    }
    text.get(..end).ok_or_else(invalid)
}

fn completion(prefix: &str, response: &Value, native: bool) -> io::Result<String> {
    let text = response["content"].as_str().ok_or_else(|| io::Error::other("no completion"))?;
    // A cutoff at an operator or token limit is not a complete command.
    let finished = match response["stop_type"].as_str() {
        Some("eos") => true,
        Some("word") => matches!(
            response["stopping_word"].as_str(),
            Some("\n" | "<|im_end|>" | "<|end|>")
        ),
        _ => false,
    };
    if !finished || response["truncated"] == true {
        return Ok(String::new());
    }
    let suffix = if native { confident_prefix(text, response)? } else { text }.trim_end();
    if suffix.is_empty() || suffix.trim_start() == "NONE" {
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
fn terllm_preserves_partial_input_and_drops_uncertain_words() {
    let mut response = json!({"content":"tus --short", "stop_type":"eos",
        "completion_probabilities":[
            {"bytes":[116,117,115],"logprob":-0.01},
            {"bytes":[32,45,45],"logprob":-0.05},
            {"bytes":[115,104,111,114,116],"logprob":-1.0}
        ]});
    assert_eq!(completion("git sta", &response, true).unwrap(), "git status");
    response["completion_probabilities"][0]["logprob"] = json!(-1.);
    assert_eq!(completion("git sta", &response, true).unwrap(), "");
}

#[test]
fn complete_only_intact_lines() {
    let reply = |content: &str, stop: &str, word: &str| {
        completion(
            "git switch",
            &json!({
                "content": content, "stop_type": stop, "stopping_word": word
            }),
            false,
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

fn verified_model(path: &std::path::Path) -> io::Result<bool> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()) == SHA256)
}

pub fn download() -> io::Result<()> {
    let target = crate::home().join(NAME);
    let part = target.with_extension("gguf.part");
    let lock = File::create(crate::home().join("download.lock"))?;
    lock.try_lock()
        .map_err(|_| io::Error::other("download already running"))?;
    if target.is_file() && verified_model(&target)? {
        return Ok(());
    }
    let url = format!("https://huggingface.co/partum/terllm/resolve/main/v5/{NAME}");
    let status = Command::new("curl")
        .args(["-q", "--proto", "=https", "-fL", "--continue-at", "-", "-o"])
        .arg(&part)
        .arg(url)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("download interrupted; rerun to resume"));
    }
    if !verified_model(&part)? {
        fs::remove_file(part)?;
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "terllm v5 model checksum mismatch",
        ));
    }
    fs::rename(part, target)
}
