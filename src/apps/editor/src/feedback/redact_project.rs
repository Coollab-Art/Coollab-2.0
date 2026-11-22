//! Keeps the user out of the project a bug report sends, as the log does:
//! the home folder in its paths reads `~`, and the people who edited it -
//! "Jules (laptop)", their OS user and machine names by default - read
//! "Person 1", "Person 2". The project still opens: its files were not sent
//! anyway, and a person's name is only shown (`286-Bug Report Project.md`).

use crate::logging::redact_home;
use loro::{Container, LoroDoc, LoroValue, UpdateOptions, ValueOrContainer};
use utils::{Result, ResultExt, internal_error};

/// A copy of `loro` whose every string - a linked file's path, a session's
/// person, a cell of a table - names neither the home folder nor `people`.
/// Exported without its history (`Snapshot::of_state`), it leaves no trace
/// of what it replaced.
pub fn redacted(loro: &LoroDoc, people: &[String]) -> Result<LoroDoc> {
    let copy = loro.fork();
    let redactor = Redactor {
        people: people
            .iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    json_inside(name),
                    json_inside(&format!("Person {}", index + 1)),
                )
            })
            .collect(),
    };
    let LoroValue::Map(roots) = copy.get_value() else {
        return Err(internal_error!("a document's root is not a map"));
    };
    for root in roots.values() {
        if let LoroValue::Container(id) = root
            && let Some(container) = copy.get_container(id.clone())
        {
            redactor.container(&container)?;
        }
    }
    copy.commit();
    Ok(copy)
}

struct Redactor {
    /// Each person's name, and what replaces it, as JSON escapes them.
    people: Vec<(String, String)>,
}

impl Redactor {
    fn container(&self, container: &Container) -> Result<()> {
        let failed = || internal_error!("could not redact the project");
        match container {
            Container::Map(map) => {
                let mut entries = Vec::new();
                map.for_each(|key, value| entries.push((key.to_owned(), value)));
                for (key, value) in entries {
                    match value {
                        ValueOrContainer::Value(value) => {
                            if let Some(value) = self.value(&value)? {
                                map.insert(&key, value).map_err(|_| failed())?;
                            }
                        }
                        ValueOrContainer::Container(container) => self.container(&container)?,
                    }
                }
            }
            Container::List(list) => {
                for index in 0..list.len() {
                    match list.get(index) {
                        Some(ValueOrContainer::Value(value)) => {
                            if let Some(value) = self.value(&value)? {
                                list.delete(index, 1).map_err(|_| failed())?;
                                list.insert(index, value).map_err(|_| failed())?;
                            }
                        }
                        Some(ValueOrContainer::Container(container)) => {
                            self.container(&container)?
                        }
                        None => {}
                    }
                }
            }
            Container::MovableList(list) => {
                for index in 0..list.len() {
                    match list.get(index) {
                        Some(ValueOrContainer::Value(value)) => {
                            if let Some(value) = self.value(&value)? {
                                list.set(index, value).map_err(|_| failed())?;
                            }
                        }
                        Some(ValueOrContainer::Container(container)) => {
                            self.container(&container)?
                        }
                        None => {}
                    }
                }
            }
            Container::Text(text) => {
                if let Some(LoroValue::String(redacted)) =
                    self.value(&LoroValue::from(text.to_string()))?
                {
                    text.update(&redacted, UpdateOptions::default())
                        .map_err(|_| failed())?;
                }
            }
            Container::Tree(tree) => {
                for node in tree.nodes() {
                    let meta = tree.get_meta(node).map_err(|_| failed())?;
                    self.container(&Container::Map(meta))?;
                }
            }
            #[allow(
                unreachable_patterns,
                reason = "the counter is behind a feature of Loro's"
            )]
            _ => {}
        }
        Ok(())
    }

    /// `value` redacted, or `None` when it names nobody. Redacted as JSON,
    /// which reaches every string at any depth, and its keys.
    fn value(&self, value: &LoroValue) -> Result<Option<LoroValue>> {
        let json = serde_json::to_string(value).internal_context("could not read the document")?;
        let mut redacted = redact_home(&json);
        for (name, replacement) in &self.people {
            redacted = redacted.replace(name, replacement);
        }
        if redacted == json {
            return Ok(None);
        }
        serde_json::from_str(&redacted)
            .internal_context("the redacted project is not valid")
            .map(Some)
    }
}

/// `text` as it reads inside a JSON string.
fn json_inside(text: &str) -> String {
    let quoted = serde_json::Value::String(text.to_owned()).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use loro::LoroMap;

    /// Every place the document keeps a string - a value nested in a
    /// record, a list, a text, a map nested in a map - comes out naming
    /// nobody, and its history goes with the copy's export.
    #[test]
    fn a_redacted_project_names_neither_the_home_folder_nor_its_people() {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        let home = home.to_str().unwrap().to_owned();
        let picture = format!("{home}{}a.png", std::path::MAIN_SEPARATOR);
        let loro = LoroDoc::new();
        let assets = loro.get_map("assets");
        assets
            .insert(
                "1",
                serde_json::from_value::<LoroValue>(serde_json::json!({
                    "file": { "linked": { "absolute": picture, "relative": "a.png" } },
                    "refreshed_by": "Bob \"B\" (laptop)",
                }))
                .unwrap(),
            )
            .unwrap();
        loro.get_list("list").insert(0, picture.as_str()).unwrap();
        loro.get_text("text")
            .insert(0, &format!("see {picture}"))
            .unwrap();
        let nested = loro
            .get_map("sessions")
            .insert_container("abc", LoroMap::new())
            .unwrap();
        nested.insert("name", "Bob \"B\" (laptop)").unwrap();
        loro.commit();

        let copy = redacted(&loro, &["Bob \"B\" (laptop)".to_owned()]).unwrap();
        let snapshot = crate::project::copy_files(&copy, "0123456789abcdef".to_owned()).unwrap();
        let opened = LoroDoc::new();
        opened.import(&snapshot[0].1).unwrap();
        let json = serde_json::to_string(&opened.get_deep_value()).unwrap();
        assert!(!json.contains("Bob"), "{json}");
        assert!(
            !json
                .to_lowercase()
                .contains(&home.to_lowercase().replace('\\', "\\\\")),
            "{json}"
        );
        assert!(
            json.contains("Person 1") && json.contains("a.png"),
            "{json}"
        );
        // What the user had is untouched.
        assert!(
            serde_json::to_string(&loro.get_deep_value())
                .unwrap()
                .contains("Bob")
        );
    }
}
