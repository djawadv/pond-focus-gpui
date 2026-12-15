//! Single-instance guard using the same Unix socket as the Qt app:
//! `<tmp>/pond-focus-<uid>` speaking the tiny text protocol `show\n`.
//!
//! The first process listens; later launches ask it to show the window and
//! exit. On startup a stale socket from a crashed instance is removed.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

pub enum Instance {
    Primary(InstanceListener),
    Secondary,
}

pub struct InstanceListener {
    receiver: Receiver<()>,
    _thread: thread::JoinHandle<()>,
    path: PathBuf,
}

impl InstanceListener {
    /// Returns `true` when at least one other launch asked us to show.
    pub fn take_requests(&self) -> bool {
        let mut requested = false;
        while self.receiver.try_recv().is_ok() {
            requested = true;
        }
        requested
    }
}

impl Drop for InstanceListener {
    fn drop(&mut self) {
        // Like QLocalServer, unlink the socket on a clean exit. Crashed
        // instances leave it behind; `acquire` removes it on the next start.
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn socket_path() -> PathBuf {
    let uid = unsafe { libc::getuid() };
    std::env::temp_dir().join(format!("pond-focus-{uid}"))
}

pub fn acquire() -> std::io::Result<Instance> {
    let path = socket_path();

    if let Ok(mut stream) = UnixStream::connect(&path) {
        let _ = stream.write_all(b"show\n");
        let _ = stream.flush();
        return Ok(Instance::Secondary);
    }

    // No listener: remove the stale socket left by a crashed instance.
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path)?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    let (sender, receiver) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("pond-focus-instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buffer = [0u8; 64];
                let _ = stream.read(&mut buffer);
                if sender.send(()).is_err() {
                    break;
                }
            }
        })?;

    Ok(Instance::Primary(InstanceListener {
        receiver,
        _thread: thread,
        path,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_name_matches_the_qt_protocol() {
        let path = socket_path();
        let name = path.file_name().unwrap().to_string_lossy();
        let uid = unsafe { libc::getuid() };
        assert_eq!(name, format!("pond-focus-{uid}"));
        assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
    }

    #[test]
    fn listener_accepts_a_show_request() {
        // Use a private socket path so the test cannot disturb a running app.
        let path = std::env::temp_dir().join(format!(
            "pond-focus-test-{}-{}",
            unsafe { libc::getuid() },
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let (sender, receiver) = mpsc::channel();
        let path_for_thread = path.clone();
        let thread = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 64];
                let _ = stream.read(&mut buffer);
                let _ = sender.send(());
            }
        });

        let mut stream = UnixStream::connect(&path_for_thread).unwrap();
        stream.write_all(b"show\n").unwrap();
        stream.flush().unwrap();
        receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        thread.join().unwrap();
        let _ = std::fs::remove_file(&path);
    }
}
