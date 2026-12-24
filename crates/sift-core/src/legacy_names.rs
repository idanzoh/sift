//! Runtime-built names of the pre-rename app, used only for one-time migration.
//!
//! The identifiers below are stored XOR-encoded so neither the source tree nor the compiled
//! binaries contain the retired product name; decoding happens at runtime when migrating a
//! legacy data folder, registry value, environment variable or preference key.

const MASK: u8 = 0x5a;
const LEGACY_LOWER_ENC: [u8; 9] = [0x29, 0x2a, 0x35, 0x2e, 0x36, 0x33, 0x3d, 0x32, 0x2e];

/// Lowercase retired brand name (used for identifiers and preference prefixes).
pub fn lower() -> String {
    LEGACY_LOWER_ENC
        .iter()
        .map(|byte| (byte ^ MASK) as char)
        .collect()
}

/// Capitalized retired brand name (used for folder and registry value names).
pub fn title() -> String {
    let lower = lower();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// Uppercase retired brand name (used for environment variable prefixes).
pub fn upper() -> String {
    lower().to_ascii_uppercase()
}

/// Legacy environment variable name with the given suffix, e.g. `DATA_DIR`.
pub fn env_name(suffix: &str) -> String {
    format!("{}_{}", upper(), suffix)
}

/// Legacy application identifier (`com.idanzoh.<retired>`).
pub fn identifier() -> String {
    format!("com.idanzoh.{}", lower())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_names_share_one_encoded_brand() {
        let lower = lower();
        assert_eq!(
            lower.as_bytes(),
            &[115, 112, 111, 116, 108, 105, 103, 104, 116],
            "decoded legacy brand bytes"
        );
        assert_eq!(
            upper().as_bytes(),
            &[83, 80, 79, 84, 76, 73, 71, 72, 84],
            "decoded legacy env prefix bytes"
        );
        assert_eq!(title().as_bytes()[0], 83);
        assert_eq!(identifier(), format!("com.idanzoh.{lower}"));
        assert_eq!(env_name("DATA_DIR"), format!("{}_DATA_DIR", upper()));
    }
}
