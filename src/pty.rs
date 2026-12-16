use std::env;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

struct Terminal(libc::termios);
impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(0, libc::TCSANOW, &self.0);
        }
    }
}
static RESIZE: AtomicBool = AtomicBool::new(false);
extern "C" fn resize(_: libc::c_int) {
    RESIZE.store(true, Ordering::Relaxed);
}

pub fn run() -> io::Result<i32> {
    let mut token = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut token)?;
    let token = format!("{:032x}", u128::from_ne_bytes(token));
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let mut saved = unsafe { std::mem::zeroed() };
    let (mut master, mut slave) = (-1, -1);
    unsafe {
        if libc::tcgetattr(0, &mut saved) < 0
            || libc::ioctl(0, libc::TIOCGWINSZ, &mut ws) < 0
            || libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), &saved, &ws) < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let mut master = unsafe { File::from_raw_fd(master) };
    let slave = unsafe { File::from_raw_fd(slave) };
    // A leaked slave (e.g. inherited by the daemon) keeps the master alive after exit.
    if unsafe { libc::fcntl(slave.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut shell = Command::new(env::var_os("LMSUGGEST_ZSH").unwrap_or_else(|| "zsh".into()));
    shell
        .env("LMSUGGEST_PTY", &token)
        .arg0(if env::var("LMSUGGEST_LOGIN").as_deref() == Ok("1") {
            "-zsh"
        } else {
            "zsh"
        })
        .arg("-i")
        .stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    unsafe {
        if libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            return Err(io::Error::last_os_error());
        }
        shell.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
        let mut raw = saved;
        libc::cfmakeraw(&mut raw);
        if libc::tcsetattr(0, libc::TCSANOW, &raw) < 0 {
            return Err(io::Error::last_os_error());
        }
        libc::signal(libc::SIGWINCH, resize as *const () as libc::sighandler_t);
    }
    let _restore = Terminal(saved);
    let mut child = shell.spawn()?;
    drop(shell);
    let mut markers = Markers::new(&token);
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut buf = [0; 8192];
    let mut fds = [0, master.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        if RESIZE.swap(false, Ordering::Relaxed) {
            unsafe {
                libc::ioctl(0, libc::TIOCGWINSZ, &mut ws);
                libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &ws);
            }
        }
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, 500) };
        if ready == 0 && child.try_wait()?.is_some() {
            break;
        }
        if ready < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if fds[1].revents != 0 {
            let Ok(n @ 1..) = master.read(&mut buf) else {
                break;
            };
            markers.push(&buf[..n], &mut out)?;
            out.flush()?;
        }
        if fds[0].revents != 0 {
            let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 || master.write_all(&buf[..n as usize]).is_err() {
                break;
            }
        }
    }
    drop(master);
    let status = child.wait()?;
    // Exit 125 is reserved for failure before the new shell started.
    Ok(match status.code() {
        Some(125) => 124,
        Some(code) => code,
        None => 128 + status.signal().unwrap_or(0),
    })
}

struct Markers {
    prefix: Vec<u8>,
    pending: Vec<u8>,
    window: Option<(String, String, Vec<u8>)>,
}
impl Markers {
    fn new(token: &str) -> Self {
        Self {
            prefix: format!("\x1b]777;{token};").into_bytes(),
            pending: vec![],
            window: None,
        }
    }
    fn push(&mut self, bytes: &[u8], out: &mut impl Write) -> io::Result<()> {
        // Only delay a possible marker split across reads, never the last bytes of a prompt.
        if self.pending.is_empty() && self.window.is_none() && !bytes.contains(&27) {
            return out.write_all(bytes);
        }
        for &b in bytes {
            if b == 27 && !self.pending.is_empty() {
                self.flush(out)?;
            }
            self.pending.push(b);
            if self.pending.len() <= self.prefix.len() && self.prefix.starts_with(&self.pending) {
                continue;
            }
            if self.pending.starts_with(&self.prefix) && self.pending.len() < 160 {
                if b != 7 {
                    continue;
                }
                let frame = String::from_utf8_lossy(
                    &self.pending[self.prefix.len()..self.pending.len() - 1],
                );
                match frame.split(';').collect::<Vec<_>>().as_slice() {
                    ["start", sid, seq] => {
                        self.window = Some((sid.to_string(), seq.to_string(), vec![]))
                    }
                    ["end", sid, seq] => {
                        if let Some((s, q, data)) = self.window.take() {
                            if s == *sid && q == *seq && !data.is_empty() {
                                crate::capture(&s, &q, &String::from_utf8_lossy(&data));
                            }
                        }
                    }
                    _ => self.window = None,
                }
                self.pending.clear();
            } else {
                self.flush(out)?;
            }
        }
        Ok(())
    }
    fn flush(&mut self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&self.pending)?;
        if let Some((_, _, data)) = &mut self.window {
            // Keep one overflow byte so a partial table cannot appear complete.
            let remaining = 8193 - data.len();
            data.extend_from_slice(&self.pending[..remaining.min(self.pending.len())]);
            if data.ends_with(b"\x1b[?1049h")
                || data.ends_with(b"\x1b[?1047h")
                || data.ends_with(b"\x1b[?47h")
            {
                self.window = None;
            }
        }
        self.pending.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_markers_do_not_swallow_prompts_or_other_escapes() {
        let mut s = Markers::new("t");
        let mut out = vec![];
        s.push(b"prompt\x1b]777;t;sta", &mut out).unwrap();
        assert_eq!(out, b"prompt");
        s.push(
            b"rt;s;1\x07before\x1b[?1049hhidden\x1b[?1049l\x1b]777;t;end;s;1\x07done",
            &mut out,
        )
        .unwrap();
        assert!(s.window.is_none());
        assert_eq!(out, b"promptbefore\x1b[?1049hhidden\x1b[?1049ldone");
    }
}
