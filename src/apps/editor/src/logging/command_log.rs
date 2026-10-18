//! The log's line for every command run, and one line per gesture rather
//! than one per frame: a drag sends a `move_nodes` every frame, and the log
//! says "Move nodes x120 over 2.1 s". A gesture is what the undo history
//! makes one entry of, so the log and the undo steps always agree. The one
//! writer of `coollab::command` lines, so a gesture's line always comes
//! before the next command's.

#[derive(Default)]
pub struct CommandLog {
    current: Option<Gesture>,
}

struct Gesture {
    /// `History::gesture`'s number.
    number: u64,
    name: String,
    origin: &'static str,
    count: u32,
    first_at: f64,
    last_at: f64,
}

impl CommandLog {
    /// A command that joined the undo history's gesture `number`: the
    /// gesture's line grows, or a new one starts, which writes the
    /// previous one's line.
    pub fn gesture(&mut self, number: u64, name: &str, origin: &'static str, now: f64) {
        if let Some(gesture) = &mut self.current
            && gesture.number == number
        {
            gesture.count += 1;
            gesture.last_at = now;
            return;
        }
        self.flush();
        self.current = Some(Gesture {
            number,
            name: name.to_owned(),
            origin,
            count: 1,
            first_at: now,
            last_at: now,
        });
    }

    /// A command that is not part of a gesture: it ends the one under way.
    pub fn command(&mut self, line: impl std::fmt::Display) {
        self.flush();
        tracing::info!(target: "coollab::command", "{line}");
    }

    fn flush(&mut self) {
        if let Some(gesture) = self.current.take() {
            tracing::info!(
                target: "coollab::command",
                "{}: {} x{} over {:.1} s",
                gesture.origin,
                gesture.name,
                gesture.count,
                gesture.last_at - gesture.first_at
            );
        }
    }
}

/// The gesture under way when the editor closes is the session's last line.
impl Drop for CommandLog {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::test_support::logged;

    #[test]
    fn the_gesture_under_way_is_logged_when_the_log_goes() {
        let text = logged(|| {
            let mut log = CommandLog::default();
            log.gesture(1, "Move nodes", "ui", 0.0);
            log.gesture(1, "Move nodes", "ui", 0.5);
        });
        assert!(text.contains("Move nodes x2"), "{text}");
    }

    #[test]
    fn a_new_undo_entry_is_a_new_line() {
        let text = logged(|| {
            let mut log = CommandLog::default();
            log.gesture(1, "Move nodes", "ui", 0.0);
            log.gesture(2, "Move nodes", "ui", 0.1);
        });
        assert_eq!(text.matches("x1").count(), 2, "{text}");
    }

    #[test]
    fn a_gesture_is_logged_before_the_command_that_ends_it() {
        let text = logged(|| {
            let mut log = CommandLog::default();
            log.gesture(1, "Move nodes", "ui", 0.0);
            log.command("ui: Undo -> done");
        });
        let gesture = text.find("Move nodes").unwrap();
        let undo = text.find("Undo").unwrap();
        assert!(gesture < undo, "{text}");
    }
}
