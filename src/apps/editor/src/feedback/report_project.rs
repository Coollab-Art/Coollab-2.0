//! The project a bug report sends: the document as it is now, without its
//! history, and naming nobody, as the log does - the home folder in its paths
//! reads `~`, and each person who edited it ("Jules (laptop)", their OS user
//! and machine names by default) reads "Person 1", "Person 2". Rewriting them
//! breaks nothing: the linked files are not sent, and a name is only
//! displayed (`286-Bug Report Project.md`).

use crate::document::Document;
use crate::logging::HomeRedactor;
use crate::project::{ProjectFolderFiles, Snapshot, new_project_files};
use loro::{Container, LoroDoc, LoroValue, UpdateOptions, ValueOrContainer};
use std::collections::BTreeSet;
use utils::{Result, ResultExt, internal_error};

/// What a bug report's project is made from.
#[derive(Clone, Debug)]
pub struct ProjectToSend {
    /// The whole document, exported as saving it does.
    document: Vec<u8>,
    /// Who edited it, each once, in alphabetical order.
    people: BTreeSet<String>,
}

impl ProjectToSend {
    /// What the UI thread takes of `document`: exporting it is the one step
    /// that needs the document; the rest is [`Self::into_files`]'s.
    pub fn of(document: &Document) -> Result<Self> {
        let people = document
            .session_people()
            .map(|person| person.name.clone())
            .filter(|name| !name.is_empty())
            .collect();
        Self::of_loro(document.loro(), people)
    }

    pub(super) fn of_loro(loro: &LoroDoc, people: BTreeSet<String>) -> Result<Self> {
        Ok(Self {
            document: Snapshot::of(loro)?.into_bytes(),
            people,
        })
    }

    /// The files of the project folder to send, redacted and without the
    /// document's history. Slow: off the UI thread.
    pub fn into_files(self) -> Result<ProjectFolderFiles> {
        let loro = LoroDoc::new();
        loro.import(&self.document)
            .internal_context("could not read the project's document")?;
        Redactor::new(&self.people).redact_document(&loro)?;
        new_project_files(&loro)
    }
}

struct Redactor {
    home: HomeRedactor,
    /// Each person's name and what replaces it, longest name first, so a
    /// name holding another is replaced whole.
    people: Vec<(String, String)>,
}

impl Redactor {
    fn new(people: &BTreeSet<String>) -> Self {
        let mut people: Vec<(String, String)> = people
            .iter()
            .enumerate()
            .map(|(index, name)| (name.clone(), format!("Person {}", index + 1)))
            .collect();
        people.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        Self {
            home: HomeRedactor::new(dirs::home_dir()),
            people,
        }
    }

    /// Rewrites every string of `loro`, at any depth.
    fn redact_document(&self, loro: &LoroDoc) -> Result<()> {
        let LoroValue::Map(roots) = loro.get_value() else {
            return Err(internal_error!("a document's root is not a map"));
        };
        for root in roots.values() {
            if let LoroValue::Container(id) = root
                && let Some(container) = loro.get_container(id.clone())
            {
                self.redact_container(&container)?;
            }
        }
        loro.commit();
        Ok(())
    }

    fn redact_container(&self, container: &Container) -> Result<()> {
        match container {
            Container::Map(map) => {
                let mut entries = Vec::new();
                map.for_each(|key, value| entries.push((key.to_owned(), value)));
                for (key, value) in entries {
                    self.redact_item(value, |value| map.insert(&key, value))?;
                }
            }
            Container::List(list) => {
                for index in 0..list.len() {
                    if let Some(item) = list.get(index) {
                        self.redact_item(item, |value| {
                            list.delete(index, 1)?;
                            list.insert(index, value)
                        })?;
                    }
                }
            }
            Container::MovableList(list) => {
                for index in 0..list.len() {
                    if let Some(item) = list.get(index) {
                        self.redact_item(item, |value| list.set(index, value))?;
                    }
                }
            }
            Container::Text(text) => {
                let content = text.to_string();
                let redacted = self.redacted_text(&content);
                if redacted != content {
                    text.update(&redacted, UpdateOptions::default())
                        .internal_context("could not redact the project")?;
                }
            }
            Container::Tree(tree) => {
                for node in tree.nodes() {
                    let meta = tree
                        .get_meta(node)
                        .internal_context("could not redact the project")?;
                    self.redact_container(&Container::Map(meta))?;
                }
            }
            // A number.
            Container::Counter(_) => {}
            // Skipped, it could leak what it holds.
            Container::Unknown(_) => {
                return Err(internal_error!(
                    "the project holds a container of a kind we can't redact"
                ));
            }
        }
        Ok(())
    }

    /// Redacts the item of a map or a list: a container in place, a value by
    /// `replace`, when redacting changes it.
    fn redact_item<E: std::error::Error + Send + Sync + 'static>(
        &self,
        item: ValueOrContainer,
        replace: impl FnOnce(LoroValue) -> std::result::Result<(), E>,
    ) -> Result<()> {
        match item {
            ValueOrContainer::Value(value) => {
                let redacted = self.redacted_value(&value);
                if redacted != value {
                    replace(redacted).internal_context("could not redact the project")?;
                }
                Ok(())
            }
            ValueOrContainer::Container(container) => self.redact_container(&container),
        }
    }

    /// `value` with its strings redacted, at any depth. A map's keys are left
    /// alone: they are the names of fields and of ids, never a path or a
    /// person.
    fn redacted_value(&self, value: &LoroValue) -> LoroValue {
        match value {
            LoroValue::String(text) => LoroValue::from(self.redacted_text(text)),
            LoroValue::List(items) => LoroValue::from(
                items
                    .iter()
                    .map(|item| self.redacted_value(item))
                    .collect::<Vec<_>>(),
            ),
            LoroValue::Map(fields) => LoroValue::from(
                fields
                    .iter()
                    .map(|(key, field)| (key.clone(), self.redacted_value(field)))
                    .collect::<std::collections::HashMap<_, _>>(),
            ),
            LoroValue::Null
            | LoroValue::Bool(_)
            | LoroValue::Double(_)
            | LoroValue::I64(_)
            | LoroValue::Binary(_)
            | LoroValue::Container(_) => value.clone(),
        }
    }

    /// `text` with the home folder and every person replaced.
    fn redacted_text(&self, text: &str) -> String {
        let mut redacted = self.home.redact(text);
        for (name, replacement) in &self.people {
            if redacted.contains(name.as_str()) {
                redacted = redacted.replace(name.as_str(), replacement);
            }
        }
        redacted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loro::LoroMap;

    /// Every place the document keeps a string - a value nested in a
    /// record, a list, a text, a map nested in a map - comes out naming
    /// nobody, and the export leaves the replaced values behind.
    #[test]
    fn a_report_s_project_names_neither_the_home_folder_nor_its_people() {
        let home = dirs::home_dir().expect("a home folder");
        let home = home.to_str().unwrap().to_owned();
        let picture = format!("{home}{}a.png", std::path::MAIN_SEPARATOR);
        // The second name holds the first: replaced first, the first would
        // leave " (old)" behind.
        let (bob, bob_old) = ("Bob \"B\" (laptop)", "Bob \"B\" (laptop) (old)");
        let loro = LoroDoc::new();
        loro.get_map("assets")
            .insert(
                "1",
                serde_json::from_value::<LoroValue>(serde_json::json!({
                    "file": { "linked": { "absolute": picture, "relative": "a.png" } },
                    "refreshed_by": bob_old,
                }))
                .unwrap(),
            )
            .unwrap();
        loro.get_list("list").insert(0, picture.as_str()).unwrap();
        loro.get_text("text")
            .insert(0, &format!("see {picture}"))
            .unwrap();
        loro.get_map("sessions")
            .insert_container("abc", LoroMap::new())
            .unwrap()
            .insert("name", bob)
            .unwrap();
        loro.commit();

        let people = BTreeSet::from([bob.to_owned(), bob_old.to_owned()]);
        let files = ProjectToSend::of_loro(&loro, people)
            .unwrap()
            .into_files()
            .unwrap();
        let (_, snapshot) = files
            .iter()
            .find(|(path, _)| {
                path.extension()
                    .is_some_and(|extension| extension == "loro")
            })
            .unwrap();
        let opened = LoroDoc::new();
        opened.import(snapshot).unwrap();
        let json = serde_json::to_string(&opened.get_deep_value()).unwrap();
        assert!(!json.contains("Bob") && !json.contains("(old)"), "{json}");
        let escaped_home = home.to_lowercase().replace('\\', "\\\\");
        assert!(!json.to_lowercase().contains(&escaped_home), "{json}");
        assert!(
            json.contains("Person 1") && json.contains("Person 2") && json.contains("a.png"),
            "{json}"
        );
        assert!(json.contains("\"file\""), "a key is left alone: {json}");
    }
}
