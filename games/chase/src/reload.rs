//! Tuning hot reload: a background thread watches `tuning.ron` and sends
//! each new, valid version to the frame loop, which never blocks on I/O.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use chase::runner::Tuning;

const POLL: Duration = Duration::from_millis(250);

/// Starts watching `path`. Each time its bytes change the receiver gets the
/// parsed tuning, or the reason it was rejected. The thread ends when the
/// receiver is dropped.
// shortcut: polls file contents instead of OS change events; fine for one
// small file, switch to a watcher crate if many assets reload.
pub fn watch(path: PathBuf) -> Receiver<Result<Tuning, String>> {
    let (tx, rx) = mpsc::channel();
    // Read before the thread starts, so a change right after `watch` counts.
    let mut last = std::fs::read(&path).ok();
    thread::spawn(move || {
        loop {
            thread::sleep(POLL);
            // Unreadable or empty: deleted or mid-save, try again next poll.
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            if last.as_ref() == Some(&bytes) {
                continue;
            }
            let result = String::from_utf8(bytes.clone())
                .map_err(|e| e.to_string())
                .and_then(|text| Tuning::from_ron(&text).map_err(|e| e.to_string()));
            last = Some(bytes);
            if tx.send(result).is_err() {
                return;
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use chase::runner::TUNING;

    #[test]
    fn sends_each_change_and_rejects_bad_tuning() {
        let dir = std::env::temp_dir().join(format!("chase-reload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tuning.ron");
        std::fs::write(&path, TUNING).unwrap();
        let rx = watch(path.clone());
        let wait = Duration::from_secs(5);

        let faster = TUNING.replace("walk_speed: ", "walk_speed: 1");
        std::fs::write(&path, &faster).unwrap();
        let t = rx.recv_timeout(wait).unwrap().unwrap();
        assert_eq!(t, Tuning::from_ron(&faster).unwrap());

        std::fs::write(&path, "not ron").unwrap();
        assert!(rx.recv_timeout(wait).unwrap().is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
