use super::{from_loro, to_loro};
use control::{ControlChangeId, DeviceName, Reading};
use loro::LoroDoc;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt};

/// The root map of how each control's messages are read, by control (`reading_key`): a
/// control's own, shared by every mapping of it, and kept when its last mapping goes, since the
/// device still sends what it sent.
pub(in crate::document) const CONTROL_READINGS: &str = "control_readings";

pub(in crate::document) fn set_control_reading(
    doc: &LoroDoc,
    control: &ControlChangeId,
    reading: Reading,
) -> Result<()> {
    doc.get_map(CONTROL_READINGS)
        .insert(&reading_key(control), to_loro(&reading)?)
        .internal_context("could not write how a control is read")
}

pub(in crate::document) fn control_readings(
    doc: &LoroDoc,
) -> Result<BTreeMap<ControlChangeId, Reading>> {
    let stored: BTreeMap<String, Reading> =
        from_loro(doc.get_map(CONTROL_READINGS).get_deep_value())?;
    stored
        .into_iter()
        .map(|(key, reading)| {
            let control = reading_key_control(&key).with_internal_context(|| {
                format!("'{key}' in the document's control readings is not a control")
            })?;
            Ok((control, reading))
        })
        .collect()
}

/// `channel/number/device`: the device last, since its name may hold a `/`.
fn reading_key(control: &ControlChangeId) -> String {
    format!("{}/{}/{}", control.channel, control.number, control.device)
}

/// The control a [`reading_key`] names.
fn reading_key_control(key: &str) -> Result<ControlChangeId> {
    let mut parts = key.splitn(3, '/');
    let mut next = || {
        parts
            .next()
            .internal_context("a part of the key is missing")
    };
    let channel = next()?.parse()?;
    let number = next()?.parse()?;
    let device = DeviceName(next()?.to_owned());
    Ok(ControlChangeId {
        device,
        channel,
        number,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device's name may hold the key's separator.
    #[test]
    fn a_key_names_its_control_back() {
        let control = ControlChangeId {
            device: DeviceName("Arturia/BeatStep".into()),
            channel: 3,
            number: 14,
        };
        assert_eq!(
            reading_key_control(&reading_key(&control)).unwrap(),
            control
        );
    }
}
