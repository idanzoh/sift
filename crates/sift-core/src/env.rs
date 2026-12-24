//! Environment overrides with legacy pre-rename fallback.
//!
//! Settings read `SIFT_<NAME>` first and fall back to the earlier variable naming
//! scheme so existing scripts and tooling keep working.

use std::ffi::OsString;

pub const PREFIX: &str = "SIFT_";

/// Look up `SIFT_<name>`, then the pre-rename variable name, ignoring empty values.
pub fn var(name: &str) -> Option<String> {
    var_os(name).and_then(|v| v.into_string().ok())
}

/// Same as [`var`] for non-UTF-8 values.
pub fn var_os(name: &str) -> Option<OsString> {
    lookup(name, |key| std::env::var_os(key))
}

/// Testable core of [`var_os`]: `get` receives the full variable name.
pub fn lookup<F>(name: &str, mut get: F) -> Option<OsString>
where
    F: FnMut(&str) -> Option<OsString>,
{
    let current = format!("{PREFIX}{name}");
    if let Some(value) = get(&current).filter(|v| !v.is_empty()) {
        return Some(value);
    }
    let legacy = crate::legacy_names::env_name(name);
    get(&legacy).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn getter(pairs: &[(String, String)]) -> impl FnMut(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| (k.clone(), OsString::from(v)))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn new_name_wins_over_legacy() {
        let legacy = crate::legacy_names::env_name("DATA_DIR");
        let pairs = [
            ("SIFT_DATA_DIR".to_string(), "D:\\new".to_string()),
            (legacy, "D:\\old".to_string()),
        ];
        let mut get = getter(&pairs);
        assert_eq!(lookup("DATA_DIR", &mut get), Some(OsString::from("D:\\new")));
    }

    #[test]
    fn legacy_name_is_honored_when_new_is_absent_or_empty() {
        let legacy = crate::legacy_names::env_name("DATA_DIR");
        let mut get = getter(&[(legacy.clone(), "D:\\old".to_string())]);
        assert_eq!(lookup("DATA_DIR", &mut get), Some(OsString::from("D:\\old")));

        let pairs = [
            ("SIFT_DATA_DIR".to_string(), String::new()),
            (legacy, "D:\\old".to_string()),
        ];
        let mut get = getter(&pairs);
        assert_eq!(lookup("DATA_DIR", &mut get), Some(OsString::from("D:\\old")));
    }

    #[test]
    fn missing_and_empty_values_return_none() {
        let pairs = [("SIFT_OFFLINE".to_string(), String::new())];
        let mut get = getter(&pairs);
        assert_eq!(lookup("OFFLINE", &mut get), None);
        let mut get = getter(&[]);
        assert_eq!(lookup("OFFLINE", &mut get), None);
    }
}
