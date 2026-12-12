//! The log's line for every command run, and one line per gesture rather
//! than one per frame: a drag sends a `move_nodes` every frame, and the log
//! says "Move nodes x120 over 2.1 s". A gesture is what the undo history
//! makes one entry of, so the log and the undo steps always agree; a command
//! with no undo repeated frame after frame - the preview's time dragged - is
//! folded the same way. The one writer of `coollab::command` lines, so a
//! gesture's line always comes before the next command's.

#[derive(Default)]
pub struct CommandLog {
    current: Option<Gesture>,
}

/// The longest pause between two runs of a command that still fold into one line: a few frames,
/// so a drag folds and two clicks don't.
const REPEAT_WINDOW_IN_SECONDS: f64 = 0.1;

struct Gesture {
    kind: GestureKind,
    name: String,
    origin: &'static str,
    count: u32,
    first_at: f64,
    last_at: f64,
}

enum GestureKind {
    /// Joined the undo history's gesture of this number (`History::gesture`).
    Undone(u64),
    /// Ran again within [`REPEAT_WINDOW_IN_SECONDS`], with no undo: its first run has its line
    /// already, written at once.
    Repeated,
}

impl CommandLog {
    /// A command that joined the undo history's gesture `number`: the
    /// gesture's line grows, or a new one starts, which writes the
    /// previous one's line.
    pub fn gesture(&mut self, number: u64, name: &str, origin: &'static str, now: f64) {
        if let Some(gesture) = &mut self.current
            && matches!(gesture.kind, GestureKind::Undone(current) if current == number)
        {
            gesture.count += 1;
            gesture.last_at = now;
            return;
        }
        self.flush();
        self.current = Some(Gesture {
            kind: GestureKind::Undone(number),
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

    /// A command with no undo that ran to its end, logged as `line`: folded with its runs just
    /// before, of the same name and origin, into one line after the first's.
    pub fn done(
        &mut self,
        name: &str,
        origin: &'static str,
        now: f64,
        line: impl std::fmt::Display,
    ) {
        if let Some(gesture) = &mut self.current
            && matches!(gesture.kind, GestureKind::Repeated)
            && gesture.name == name
            && gesture.origin == origin
            && now - gesture.last_at <= REPEAT_WINDOW_IN_SECONDS
        {
            gesture.count += 1;
            gesture.last_at = now;
            return;
        }
        self.command(line);
        self.current = Some(Gesture {
            kind: GestureKind::Repeated,
            name: name.to_owned(),
            origin,
            count: 1,
            first_at: now,
            last_at: now,
        });
    }

    fn flush(&mut self) {
        let Some(gesture) = self.current.take() else {
            return;
        };
        match gesture.kind {
            GestureKind::Undone(_) => tracing::info!(
                target: "coollab::command",
                "{}: {} x{} over {:.1} s",
                gesture.origin,
                gesture.name,
                gesture.count,
                gesture.last_at - gesture.first_at
            ),
            GestureKind::Repeated if gesture.count > 1 => tracing::info!(
                target: "coollab::command",
                "{}: {} again x{} over {:.1} s",
                gesture.origin,
                gesture.name,
                gesture.count - 1,
                gesture.last_at - gesture.first_at
            ),
            GestureKind::Repeated => {}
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

    /// A drag of the preview's time is one line; a run alone keeps its own.
    #[test]
    fn a_command_repeated_frame_after_frame_is_one_line() {
        let text = logged(|| {
            let mut log = CommandLog::default();
            for frame in 0..3 {
                let line = "ui: Move the preview's time -> done (0 ms)";
                log.done(
                    "Move the preview's time",
                    "ui",
                    f64::from(frame) * 0.016,
                    line,
                );
            }
            log.done("Pause the preview", "ui", 1.0, "ui: Pause -> done (0 ms)");
        });
        assert_eq!(
            text.matches("Move the preview's time -> done").count(),
            1,
            "{text}"
        );
        assert!(text.contains("Move the preview's time again x2"), "{text}");
        assert!(text.contains("ui: Pause -> done"), "{text}");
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
