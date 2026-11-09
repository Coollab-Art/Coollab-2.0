//! This session of the open project, as the others see it and it sees them:
//! its heartbeats, the watcher of the others' files, what it heard from
//! them, the consolidation waiting on their acknowledgement, and what it and
//! they changed at once. Started with the project, ended as one: another
//! project opened, this one saved elsewhere, the editor quitting.

use super::folder::Consolidation;
use super::sessions::{
    GONE_AFTER, Heartbeat, NoticeGoneSessions, Presence, ReadSessions, SayGoodbye,
    StartWatchingSessions, WriteHeartbeats,
};
use crate::document::{Conflict, Document};
use crate::watching::keep_watching;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tasks::{TaskHandle, Tasks};
use utils::{Result, foldwatch};

pub struct Session {
    /// Its name in the project's folder.
    name: String,
    presence: Presence,
    /// `None` until the session started, and once it ended.
    heartbeats: Option<TaskHandle<()>>,
    /// Watches the others' files; `None` until built, off the UI thread.
    watcher: Option<Arc<foldwatch::Watcher>>,
    /// What each other session last said, by session: its newest heartbeat.
    heard_from: BTreeMap<String, Heartbeat>,
    /// What opening consolidated, until every other session still here
    /// holds its version.
    consolidation: Option<Consolidation>,
    /// Wakes the session when the first other one still here would go stale.
    notice_gone: Option<TaskHandle<()>>,
    /// What this session and others changed at once, for the user to settle,
    /// by id: this session's alone, never stored.
    conflicts: BTreeMap<u64, Conflict>,
    conflicts_found: u64,
    /// Who else is here, by name.
    here: BTreeSet<String>,
}

impl Session {
    /// The session `name`, not started yet. `heard_from` is the newest
    /// heartbeat of each session found as the project opened.
    pub fn new(
        name: String,
        heard_from: Vec<(String, Heartbeat)>,
        consolidation: Option<Consolidation>,
    ) -> Self {
        let mut session = Self {
            name,
            presence: Presence::default(),
            heartbeats: None,
            watcher: None,
            heard_from: BTreeMap::new(),
            consolidation,
            notice_gone: None,
            conflicts: BTreeMap::new(),
            conflicts_found: 0,
            here: BTreeSet::new(),
        };
        for (other, heartbeat) in heard_from {
            session.heard_from(other, heartbeat);
        }
        session
    }

    /// Starts it, in the project in `folder`, which is on disk: says it is
    /// here, and starts watching the others.
    pub fn start(&mut self, tasks: &Tasks, folder: &Path) -> Result<()> {
        self.heartbeats = Some(tasks.spawn(WriteHeartbeats {
            folder: folder.to_owned(),
            session: self.name.clone(),
            presence: self.presence.clone(),
        })?);
        tasks.spawn(StartWatchingSessions {
            folder: folder.to_owned(),
            session: self.name.clone(),
        })?;
        Ok(())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Watches the others' files with `watcher`, those of the project in
    /// `folder`.
    pub fn watch(
        &mut self,
        tasks: &Tasks,
        folder: &Path,
        watcher: foldwatch::Watcher,
    ) -> Result<()> {
        let watcher = Arc::new(watcher);
        let folder = folder.to_owned();
        keep_watching(
            tasks,
            &watcher,
            "the project's other sessions",
            move |watcher| ReadSessions {
                watcher,
                folder: folder.clone(),
            },
        )?;
        self.watcher = Some(watcher);
        Ok(())
    }

    /// The other session `session` said `heartbeat`; an older one than it
    /// said already is no news, one of the same second may hold more.
    pub fn heard_from(&mut self, session: String, heartbeat: Heartbeat) {
        let is_newer = self
            .heard_from
            .get(&session)
            .is_none_or(|known| known.written_at_unix_seconds <= heartbeat.written_at_unix_seconds);
        if is_newer {
            self.heard_from.insert(session, heartbeat);
        }
    }

    /// The other sessions still here at `now_unix_seconds`, each with how
    /// long ago it last said so.
    pub fn others_here(&self, now_unix_seconds: u64) -> impl Iterator<Item = (&str, Duration)> {
        self.heard_from
            .iter()
            .filter(move |(_, heartbeat)| heartbeat.is_fresh(now_unix_seconds))
            .map(move |(session, heartbeat)| (session.as_str(), heartbeat.age(now_unix_seconds)))
    }

    /// Who else is here, by name, as of the last [`Self::update`].
    pub fn here(&self) -> &BTreeSet<String> {
        &self.here
    }

    /// Takes in what the others said and who `document` says they are: who
    /// is here, the consolidation done once all of them hold it - its files
    /// to delete returned - and when to look again, which is when the first
    /// of them would go stale. For the session of the project in `folder`.
    pub fn update(
        &mut self,
        tasks: &Tasks,
        folder: &Path,
        document: &Document,
    ) -> Result<Option<Vec<PathBuf>>> {
        let now = utils::now_unix_seconds();
        self.here = self
            .others_here(now)
            .map(|(session, _)| document.person_name(session))
            .collect();
        let goes_stale_in = self
            .others_here(now)
            .map(|(_, age)| GONE_AFTER.saturating_sub(age))
            .min();
        self.notice_gone = goes_stale_in
            .map(|after| {
                tasks.spawn(NoticeGoneSessions {
                    folder: folder.to_owned(),
                    session: self.name.clone(),
                    // Past it, so the session is stale by then.
                    after: after + Duration::from_secs(1),
                })
            })
            .transpose()?;
        let all_hold = self.consolidation.as_ref().is_some_and(|consolidation| {
            self.heard_from
                .values()
                .filter(|heartbeat| heartbeat.is_fresh(now))
                .all(|heartbeat| heartbeat.holds(&consolidation.version))
        });
        Ok(all_hold
            .then(|| self.consolidation.take())
            .flatten()
            .map(|consolidation| consolidation.covers))
    }

    /// What this session and others changed at once, not settled yet, by id.
    pub fn conflicts(&self) -> &BTreeMap<u64, Conflict> {
        &self.conflicts
    }

    /// Offers `found` to settle, each with an id of its own.
    pub fn found_conflicts(&mut self, found: Vec<Conflict>) {
        for conflict in found {
            self.conflicts_found += 1;
            self.conflicts.insert(self.conflicts_found, conflict);
        }
    }

    /// Takes the conflicts `previous` has not settled, ids included: the
    /// session goes on in another folder.
    pub fn carry_conflicts(&mut self, previous: &mut Session) {
        std::mem::swap(&mut self.conflicts, &mut previous.conflicts);
        self.conflicts_found = previous.conflicts_found;
    }

    /// Settles the conflict `id`: no longer offered. `None` when it is not.
    pub fn settle_conflict(&mut self, id: u64) -> Option<Conflict> {
        self.conflicts.remove(&id)
    }

    /// Ends the session of the project in `folder`: its heartbeats stop, and
    /// are removed so the others take it for gone at once. Once; ending it
    /// again, or one that never started, does nothing.
    pub fn end(&mut self, tasks: &Tasks, folder: &Path) -> Result<()> {
        let Some(heartbeats) = self.heartbeats.take() else {
            return Ok(());
        };
        heartbeats.cancel();
        self.watcher = None;
        self.notice_gone = None;
        tasks.spawn(SayGoodbye {
            folder: folder.to_owned(),
            session: self.name.clone(),
            presence: self.presence.clone(),
        })?;
        Ok(())
    }
}
