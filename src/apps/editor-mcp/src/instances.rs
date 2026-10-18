//! Which running editor the tools talk to, from the session directory.

use editor_session::SessionRecord;

pub fn running_process_ids() -> Vec<u32> {
    running_sessions()
        .map(|sessions| sessions.iter().map(|session| session.process_id).collect())
        .unwrap_or_default()
}

/// Which editor to talk to. Explicit: the selected one while it runs, else
/// the only one; several must be chosen from, none is said plainly. An editor
/// is its process, never its port, which the next one may take.
pub fn choose(
    sessions: &[SessionRecord],
    selected: &mut Option<SessionRecord>,
) -> Result<SessionRecord, String> {
    if let Some(chosen) = selected
        && sessions
            .iter()
            .any(|session| session.process_id == chosen.process_id)
    {
        return Ok(chosen.clone());
    }
    *selected = None;
    match sessions {
        [] => Err("No Coollab editor is running - start Coollab and try again.".to_owned()),
        [only] => Ok(only.clone()),
        several => Err(format!(
            "Several Coollab editors are running; pick one with `instances.select` and its port.\n{}",
            describe_instances(several)
        )),
    }
}

/// The running editors, oldest first, with any failure to read the session
/// directory as the sentence a tool result carries.
pub fn running_sessions() -> Result<Vec<SessionRecord>, String> {
    editor_session::running_sessions().map_err(|error| error.to_string())
}

pub fn describe_instances(sessions: &[SessionRecord]) -> String {
    if sessions.is_empty() {
        return "No Coollab editor is running.".to_owned();
    }
    sessions
        .iter()
        .map(|session| {
            format!(
                "- port {}: project \"{}\", launched at {} (unix seconds), commit {}, built at {}",
                session.port,
                session.project,
                session.launched_at_unix_seconds,
                session.build.git_commit,
                session
                    .build
                    .built_at_unix_seconds
                    .map_or("an unknown time".to_owned(), |seconds| format!(
                        "{seconds} (unix seconds)"
                    )),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_session::BuildIdentity;

    fn session(port: u16) -> SessionRecord {
        SessionRecord {
            port,
            token: String::new(),
            process_id: u32::from(port),
            project: String::new(),
            launched_at_unix_seconds: 0,
            build: BuildIdentity {
                executable: String::new(),
                git_commit: String::new(),
                built_at_unix_seconds: None,
                version: String::new(),
            },
        }
    }

    #[test]
    fn the_only_editor_is_used() {
        let chosen = choose(&[session(1509)], &mut None).unwrap();
        assert_eq!(chosen.port, 1509);
    }

    #[test]
    fn several_editors_are_never_guessed_between() {
        assert!(choose(&[session(1509), session(1510)], &mut None).is_err());
    }

    #[test]
    fn the_selected_editor_wins_while_it_runs() {
        let mut selected = Some(session(1510));
        let chosen = choose(&[session(1509), session(1510)], &mut selected).unwrap();
        assert_eq!(chosen.port, 1510);
    }

    /// A selection is dropped with its editor, so the next one to take its
    /// port is not picked on its behalf.
    #[test]
    fn a_selected_editor_that_quit_is_forgotten() {
        let mut selected = Some(session(1510));
        let successor = SessionRecord {
            process_id: 42,
            ..session(1510)
        };
        assert!(choose(&[session(1509), successor], &mut selected).is_err());
        assert!(selected.is_none());
    }

    #[test]
    fn no_editor_says_to_start_one() {
        assert!(choose(&[], &mut None).is_err());
    }
}
