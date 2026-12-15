//! A copy of the window's stdout and stderr in `~/.sliver/logs/sliver.log` (or `$SLIVER_LOG_DIR`),
//! readable by the user's account only. `SLIVER_LOG=off` turns it off.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;

/// The terminal descriptor and the copying thread, kept to finish the log on exit.
static TEE: Mutex<Option<(i32, std::thread::JoinHandle<()>)>> = Mutex::new(None);

const ROTATE_AT: u64 = 2 * 1024 * 1024;
const MAX_WRITTEN: u64 = 8 * 1024 * 1024;

pub fn log_path() -> Option<PathBuf> {
    if std::env::var("SLIVER_LOG").is_ok_and(|v| v == "off") {
        return None;
    }
    let dir = match std::env::var_os("SLIVER_LOG_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".sliver").join("logs"),
    };
    Some(dir.join("sliver.log"))
}

/// Sends what the process prints to the terminal and to the log file. Returns the file path.
#[cfg(unix)]
pub fn tee_output() -> Option<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::FromRawFd;

    let path = log_path()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > ROTATE_AT) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let mut file = OpenOptions::new().create(true).append(true).mode(0o600).open(&path).ok()?;
    let _ = writeln!(file, "---- sliver gui started (pid {})", std::process::id());

    let mut fds = [0; 2];
    // SAFETY: pipe fills two descriptors; dup keeps the terminal; dup2 moves stdout and stderr
    // onto the pipe. Each descriptor is then owned by exactly one File.
    let terminal = unsafe {
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return None;
        }
        let terminal = libc::dup(libc::STDOUT_FILENO);
        if terminal < 0 {
            return None;
        }
        libc::dup2(fds[1], libc::STDOUT_FILENO);
        libc::dup2(fds[1], libc::STDERR_FILENO);
        libc::close(fds[1]);
        terminal
    };
    let restore = unsafe { libc::dup(terminal) };
    let terminal = unsafe { File::from_raw_fd(terminal) };
    let mut reader = unsafe { File::from_raw_fd(fds[0]) };
    let handle = std::thread::Builder::new()
        .name("sliver-log".into())
        .spawn(move || {
            let mut terminal = terminal;
            let mut written = 0u64;
            let mut buf = [0u8; 8192];
            let mut line_start = true;
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let _ = terminal.write_all(&buf[..n]);
                if written < MAX_WRITTEN {
                    // each line of the file starts with the local time
                    let mut stamped = Vec::with_capacity(n + 32);
                    for &b in &buf[..n] {
                        if line_start {
                            stamped.extend_from_slice(clock().as_bytes());
                        }
                        stamped.push(b);
                        line_start = b == b'\n';
                    }
                    let _ = file.write_all(&stamped);
                    written += n as u64;
                    if written >= MAX_WRITTEN {
                        let _ = writeln!(file, "---- log full: the rest goes to the terminal only");
                    }
                }
            }
        })
        .ok()?;
    *TEE.lock().ok()? = Some((restore, handle));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        finish();
    }));
    Some(path)
}

#[cfg(unix)]
fn clock() -> String {
    // SAFETY: localtime_r writes only into `tm`
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        format!("{:02}:{:02}:{:02} ", tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}

/// Gives stdout and stderr back to the terminal and waits until the log has every line.
#[cfg(unix)]
pub fn finish() {
    use std::io::Write;
    let Some((terminal, handle)) = TEE.lock().ok().and_then(|mut t| t.take()) else {
        return;
    };
    let _ = std::io::stdout().flush();
    // SAFETY: the pipe's write ends are replaced by the terminal; the reader then sees the end.
    unsafe {
        libc::dup2(terminal, libc::STDOUT_FILENO);
        libc::dup2(terminal, libc::STDERR_FILENO);
        libc::close(terminal);
    }
    let _ = handle.join();
}

#[cfg(not(unix))]
pub fn tee_output() -> Option<PathBuf> {
    None
}

#[cfg(not(unix))]
pub fn finish() {}
