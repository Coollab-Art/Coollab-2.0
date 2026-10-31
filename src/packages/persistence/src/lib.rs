//! The files an app keeps between runs - settings, debug options - written so
//! that a later version can still read them: each is `{ version, data }` in
//! JSON5, and a file from an older version goes through the migrations that
//! bring it to the current one. What a file holds is told by its name, not by
//! the file. Text with no name - the clipboard - says what it holds with a
//! `format` marker ([`encode_marked`]). See `207-Project Document and Sync.md`.
//!
//! The project document is not one of these: it is a CRDT, appended to
//! records files ([`append_record`]) change by change.

mod records;

pub use records::*;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{Result, ResultExt, user_error};

/// Brings the `data` of one version to the next. A file's migrations are a
/// chain, the first taking version 1 to 2: the current version is the
/// chain's length plus one.
pub type Migration = fn(serde_json::Value) -> Result<serde_json::Value>;

/// `data` as the current version of a file whose history is `migrations`,
/// ready for [`write`]. Apart from the write so that a caller holding `data`
/// on one thread can write it from another.
pub fn encode_versioned<T: Serialize>(migrations: &[Migration], data: &T) -> Result<Vec<u8>> {
    Ok(encode(None, migrations, data)?.into_bytes())
}

/// What `write_versioned` wrote, migrated to the current version if it is
/// older - after keeping the original as `<file>.v<N>.bak`, since the version
/// that wrote it can't read it any more once it is rewritten. `None` when
/// there is no file.
pub fn read_versioned<T: DeserializeOwned>(
    path: &Path,
    migrations: &[Migration],
) -> Result<Option<T>> {
    let Some(bytes) = read(path)? else {
        return Ok(None);
    };
    let corrupt = || {
        user_error!("'{}' is not a file this version can read", path.display())
            .fix("fix it, or delete it to start from the defaults")
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| corrupt())?;
    let envelope: Envelope =
        json5::from_str(text).map_err(|error| corrupt().context(error.to_string()))?;
    verify_not_newer(
        &envelope,
        migrations,
        &format!("'{}'", path.display()),
        "open it with that newer version",
    )?;
    let Envelope {
        version, mut data, ..
    } = envelope;
    if version < current_version(migrations) {
        let backup = backup_path(path, version);
        write(&backup, &bytes).context("could not keep the file before migrating it")?;
        data = migrate(data, version, migrations)
            .with_context(|| format!("could not migrate '{}'", path.display()))?;
    }
    let read =
        serde_json::from_value(data).map_err(|error| corrupt().context(error.to_string()))?;
    Ok(Some(read))
}

/// What [`encode_versioned`] wrote, read from `text` rather than a file -
/// one inside an archive - and migrated to the current version. `name` says
/// what it is in an error.
pub fn decode_versioned<T: DeserializeOwned>(
    text: &str,
    migrations: &[Migration],
    name: &str,
) -> Result<T> {
    let unreadable = || {
        user_error!("{name} is not something this version can read").fix("check it is not damaged")
    };
    let envelope: Envelope =
        json5::from_str(text).map_err(|error| unreadable().context(error.to_string()))?;
    verify_not_newer(
        &envelope,
        migrations,
        name,
        "open it with that newer version",
    )?;
    let data = migrate(envelope.data, envelope.version, migrations)?;
    serde_json::from_value(data).map_err(|error| unreadable().context(error.to_string()))
}

/// Like [`encode_versioned`], for data with no file name to say what it is -
/// what an app puts on the clipboard: `format` names it, so reading it back
/// can tell it from any other text.
pub fn encode_marked<T: Serialize>(
    format: &str,
    migrations: &[Migration],
    data: &T,
) -> Result<String> {
    encode(Some(format), migrations, data)
}

/// What [`encode_marked`] wrote as `format`, migrated to the current version;
/// `None` when `text` is anything else. A user error when a newer version
/// wrote it, or when it is damaged.
pub fn decode_marked<T: DeserializeOwned>(
    text: &str,
    format: &str,
    migrations: &[Migration],
) -> Result<Option<T>> {
    // Neither JSON5 nor marked: any other text.
    let Ok(envelope) = json5::from_str::<Envelope>(text) else {
        return Ok(None);
    };
    if envelope.format.as_deref() != Some(format) {
        return Ok(None);
    }
    let name = format!("the {format} data");
    verify_not_newer(
        &envelope,
        migrations,
        &name,
        "paste it into that newer version",
    )?;
    let data = migrate(envelope.data, envelope.version, migrations)?;
    let read = serde_json::from_value(data).map_err(|error| {
        user_error!("{name} is damaged")
            .context(error.to_string())
            .fix("copy it again")
    })?;
    Ok(Some(read))
}

/// The JSON5 both kinds of data are written as.
#[derive(Serialize, Deserialize)]
struct Envelope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    version: u64,
    data: serde_json::Value,
}

fn encode<T: Serialize>(
    format: Option<&str>,
    migrations: &[Migration],
    data: &T,
) -> Result<String> {
    let envelope = Envelope {
        format: format.map(str::to_owned),
        version: current_version(migrations),
        data: serde_json::to_value(data).internal_context("could not serialize the data")?,
    };
    json5::to_string(&envelope).internal_context("could not write JSON5")
}

/// An error naming the data `name` and proposing `fix` when a later version
/// wrote `envelope`.
fn verify_not_newer(
    envelope: &Envelope,
    migrations: &[Migration],
    name: &str,
    fix: &str,
) -> Result<()> {
    let current = current_version(migrations);
    if envelope.version > current {
        return Err(user_error!(
            "{name} was written by a newer version (its version {}, this one reads up to {current})",
            envelope.version
        )
        .fix(fix));
    }
    Ok(())
}

/// Brings `data` of `version` to the current one.
fn migrate(
    mut data: serde_json::Value,
    version: u64,
    migrations: &[Migration],
) -> Result<serde_json::Value> {
    for (from, migration) in migrations.iter().enumerate().skip(version as usize - 1) {
        data = migration(data).with_context(|| format!("from version {}", from + 1))?;
    }
    Ok(data)
}

fn current_version(migrations: &[Migration]) -> u64 {
    migrations.len() as u64 + 1
}

fn backup_path(path: &Path, version: u64) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_owned())
        .unwrap_or_default();
    name.push(format!(".v{version}.bak"));
    path.with_file_name(name)
}

#[cfg(not(target_arch = "wasm32"))]
fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    utils::read_file(path)
}

/// Replaces the file at `path` with `bytes`, atomically: a failed write
/// leaves the previous file.
#[cfg(not(target_arch = "wasm32"))]
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    utils::write_atomically(path, bytes)
}

// TODO(Web) browser storage, with the browser editor or Player.
#[cfg(target_arch = "wasm32")]
fn read(_path: &Path) -> Result<Option<Vec<u8>>> {
    Err(utils::unsupported_in_browser!("Saved settings"))
}

#[cfg(target_arch = "wasm32")]
pub fn write(_path: &Path, _bytes: &[u8]) -> Result<()> {
    Err(utils::unsupported_in_browser!("Saving settings"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use utils::OptionExt;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Current {
        name: String,
        size: i64,
    }

    /// Version 1 called `name` `title`; version 2 added `size`.
    const MIGRATIONS: &[Migration] = &[
        |mut data| {
            let title = data
                .as_object_mut()
                .and_then(|data| data.remove("title"))
                .internal_context("no title")?;
            data["name"] = title;
            Ok(data)
        },
        |mut data| {
            data["size"] = serde_json::json!(1);
            Ok(data)
        },
    ];

    fn file(folder: &tempfile::TempDir) -> PathBuf {
        folder.path().join("settings.json5")
    }

    #[test]
    fn what_is_written_reads_back() {
        let folder = tempfile::tempdir().unwrap();
        let data = Current {
            name: "a".into(),
            size: 3,
        };
        write(
            &file(&folder),
            &encode_versioned(MIGRATIONS, &data).unwrap(),
        )
        .unwrap();
        let read: Option<Current> = read_versioned(&file(&folder), MIGRATIONS).unwrap();
        assert_eq!(read, Some(data));
    }

    /// Read from text - inside an archive - an older version is migrated
    /// as from a file.
    #[test]
    fn versioned_text_reads_back_migrated() {
        let old = "{ version: 1, data: { title: 'a' } }";
        let read: Current = decode_versioned(old, MIGRATIONS, "the test data").unwrap();
        assert_eq!(read.name, "a");
        assert!(decode_versioned::<Current>("hello", MIGRATIONS, "the test data").is_err());
    }

    /// Marked data reads back, migrated; any other text - another app's,
    /// another format's - is not it, and only a newer version is an error.
    #[test]
    fn marked_data_reads_back_and_other_text_is_none() {
        let data = Current {
            name: "a".into(),
            size: 3,
        };
        let text = encode_marked("test-things", MIGRATIONS, &data).unwrap();
        let read: Option<Current> = decode_marked(&text, "test-things", MIGRATIONS).unwrap();
        assert_eq!(read, Some(data));

        let old = "{ format: 'test-things', version: 1, data: { title: 'a' } }";
        let read: Option<Current> = decode_marked(old, "test-things", MIGRATIONS).unwrap();
        assert_eq!(read.unwrap().name, "a");

        for other in [text.as_str(), "hello", "{ version: 3, data: {} }"] {
            let read = decode_marked::<Current>(other, "other-things", MIGRATIONS).unwrap();
            assert!(read.is_none());
        }

        let newer = "{ format: 'test-things', version: 9, data: {} }";
        let refused = decode_marked::<Current>(newer, "test-things", MIGRATIONS);
        assert_eq!(refused.unwrap_err().kind(), utils::ErrorKind::User);
    }

    #[test]
    fn no_file_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let read: Option<Current> = read_versioned(&file(&folder), MIGRATIONS).unwrap();
        assert!(read.is_none());
    }

    #[test]
    fn an_old_file_is_migrated_and_kept_as_a_backup() {
        let folder = tempfile::tempdir().unwrap();
        let old = "{ version: 1, data: { title: 'a' } }";
        std::fs::write(file(&folder), old).unwrap();

        let read: Option<Current> = read_versioned(&file(&folder), MIGRATIONS).unwrap();
        assert_eq!(
            read,
            Some(Current {
                name: "a".into(),
                size: 1
            })
        );
        let backup = folder.path().join("settings.json5.v1.bak");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), old);
    }

    #[test]
    fn a_newer_file_is_refused_as_the_users_to_fix() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(file(&folder), "{ version: 9, data: {} }").unwrap();
        let error = read_versioned::<Current>(&file(&folder), MIGRATIONS).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert!(!error.fixes().is_empty());
    }

    #[test]
    fn a_corrupt_file_is_the_users_to_fix() {
        let folder = tempfile::tempdir().unwrap();
        for content in [
            "not json at all {",
            "{ data: {} }",
            "{ version: 3 }",
            "{ version: 3, data: { name: 1 } }",
        ] {
            std::fs::write(file(&folder), content).unwrap();
            let error = read_versioned::<Current>(&file(&folder), MIGRATIONS).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User, "{content}");
            assert!(!error.fixes().is_empty(), "{content}");
        }
    }
}
