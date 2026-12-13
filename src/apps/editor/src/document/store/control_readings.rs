use super::{from_loro, to_loro};
use control::{Control, Reading};
use loro::LoroDoc;
use std::collections::BTreeMap;
use utils::{Result, ResultExt};

/// The root map of how each control's messages are read, by control, written as its JSON: a
/// control's own, shared by every mapping of it, and kept when its last mapping goes, since the
/// device still sends what it sent.
pub(in crate::document) const CONTROL_READINGS: &str = "control_readings";

pub(in crate::document) fn set_control_reading(
    doc: &LoroDoc,
    control: &Control,
    reading: Reading,
) -> Result<()> {
    doc.get_map(CONTROL_READINGS)
        .insert(&control_key(control)?, to_loro(&reading)?)
        .internal_context("could not write how a control is read")
}

pub(in crate::document) fn control_readings(doc: &LoroDoc) -> Result<BTreeMap<Control, Reading>> {
    let stored: BTreeMap<String, Reading> =
        from_loro(doc.get_map(CONTROL_READINGS).get_deep_value())?;
    stored
        .into_iter()
        .map(|(key, reading)| {
            let control = serde_json::from_str(&key).with_internal_context(|| {
                format!("'{key}' in the document's control readings is not a control")
            })?;
            Ok((control, reading))
        })
        .collect()
}

fn control_key(control: &Control) -> Result<String> {
    serde_json::to_string(control).internal_context("could not name a control in the document")
}
