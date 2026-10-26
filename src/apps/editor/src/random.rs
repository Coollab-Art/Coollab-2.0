//! Random ids: drawn from the operating system, never seeded.

use utils::{Result, ResultExt};

pub fn random_u64() -> Result<u64> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).context("the operating system gave no random bytes")?;
    Ok(u64::from_le_bytes(bytes))
}

/// [`random_u64`] as 16 hex digits: the form of the ids written in files.
pub fn random_id() -> Result<String> {
    Ok(format!("{:016x}", random_u64()?))
}
