//! A copy of the window's stdout and stderr in `~/.sliver/logs/sliver.log` (or `$SLIVER_LOG_DIR`),
//! readable by the user's account only. `SLIVER_LOG=off` turns it off.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;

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
        File::from_raw_fd(terminal)
    };
    let mut reader = unsafe { File::from_raw_fd(fds[0]) };
    std::thread::Builder::new()
        .name("sliver-log".into())
        .spawn(move || {
            let mut terminal = terminal;
            let mut written = 0u64;
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let _ = terminal.write_all(&buf[..n]);
                if written < MAX_WRITTEN {
                    let _ = file.write_all(&buf[..n]);
                    written += n as u64;
                    if written >= MAX_WRITTEN {
                        let _ = writeln!(file, "---- log full: the rest goes to the terminal only");
                    }
                }
            }
        })
        .ok()?;
    Some(path)
}

#[cfg(not(unix))]
pub fn tee_output() -> Option<PathBuf> {
    None
}
