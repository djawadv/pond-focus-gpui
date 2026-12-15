//! Notification and chime on phase completion, matching the Qt app:
//! `notify-send` when available, a GPUI system notification otherwise, and
//! the embedded chime through `pw-play` or `paplay`.

use std::path::Path;
use std::process::{Command, Stdio};

use gpui::{App, SharedString, SystemNotification};

use crate::storage::Storage;
use crate::timer::{PhaseCompleted, Settings};

pub fn message(completed: PhaseCompleted) -> (String, String) {
    if completed.finished.is_focus() {
        (
            "Focus complete".to_string(),
            format!(
                "{} next. Step away for a moment.",
                completed.next.display_name()
            ),
        )
    } else {
        (
            "Break over".to_string(),
            "Ready when you are - back to focus.".to_string(),
        )
    }
}

pub fn announce(completed: PhaseCompleted, settings: &Settings, storage: &Storage, cx: &App) {
    let (title, body) = message(completed);

    if command_exists("notify-send") {
        let mut command = Command::new("notify-send");
        command.args(["-a", "Pond Focus"]);
        match storage.icon_path() {
            Some(icon) => {
                // The Pond shell reads the app icon (`-n`) and accepts a file
                // path there; `-i` covers daemons that read `image-path`.
                command.arg("-n").arg(&icon).arg("-i").arg(&icon);
            }
            // Without a writable cache, fall back to the themed icon name.
            None => {
                command.args(["-n", "pond-focus", "-i", "pond-focus"]);
            }
        }
        command.args([
            "-h",
            "string:desktop-entry:pond-focus",
            title.as_str(),
            body.as_str(),
        ]);
        spawn(&mut command);
    } else {
        cx.show_system_notification(SystemNotification {
            tag: SharedString::new_static("pond-focus"),
            title: title.into(),
            body: body.into(),
            actions: Vec::new(),
        });
    }

    if !settings.sound {
        return;
    }
    let Some(path) = storage.chime_path() else {
        return;
    };
    if command_exists("pw-play") {
        spawn(Command::new("pw-play").arg(path));
    } else if command_exists("paplay") {
        spawn(Command::new("paplay").arg(path));
    }
}

fn spawn(command: &mut Command) {
    command.stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(mut child) = command.spawn() {
        // Reap the child so long sessions do not accumulate zombies.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn command_exists(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| executable(&dir.join(name)))
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timer::Phase;

    #[test]
    fn focus_completion_names_the_next_break() {
        assert_eq!(
            message(PhaseCompleted {
                finished: Phase::Focus,
                next: Phase::ShortBreak,
            }),
            (
                "Focus complete".to_string(),
                "Short break next. Step away for a moment.".to_string()
            )
        );
        assert_eq!(
            message(PhaseCompleted {
                finished: Phase::Focus,
                next: Phase::LongBreak,
            }),
            (
                "Focus complete".to_string(),
                "Long break next. Step away for a moment.".to_string()
            )
        );
    }

    #[test]
    fn break_completion_returns_to_focus() {
        let (title, body) = message(PhaseCompleted {
            finished: Phase::ShortBreak,
            next: Phase::Focus,
        });
        assert_eq!(title, "Break over");
        assert_eq!(body, "Ready when you are - back to focus.");
    }
}
