// SPDX-License-Identifier: BSD-3-Clause
//!
//! Where profiles and settings live.
//!
//! The service runs in Session 0 and the panel in the user session, so both must
//! agree on one machine-wide location: `%ProgramData%\X52Pro`. `X52PRO_DATA`
//! overrides it, which is what the tests and the portable build use.

use std::path::PathBuf;

pub const APP_DIR: &str = "X52Pro";

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("X52PRO_DATA") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        if !program_data.is_empty() {
            return PathBuf::from(program_data).join(APP_DIR);
        }
    }
    // Portable fallback (also keeps unit tests independent of the host).
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("x52pro");
    }
    PathBuf::from(".").join(APP_DIR)
}

pub fn profile_directory() -> PathBuf {
    data_dir().join("profiles")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn bundle_dir() -> PathBuf {
    data_dir().join("bundled")
}

/// Sanitises a profile name the way the Linux build does: alphanumerics,
/// spaces, `-` and `_` survive, everything else becomes `_`.
pub fn sanitize_profile_name(name: &str) -> String {
    let mut safe = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' {
            safe.push(c);
        } else {
            safe.push('_');
        }
    }
    if safe.is_empty() {
        safe.push_str("profile");
    }
    safe
}

pub fn profile_path_for(name: &str) -> PathBuf {
    profile_directory().join(format!("{}.json", sanitize_profile_name(name)))
}

/// Profile names (file stems) in the profile directory, sorted.
pub fn list_profiles() -> Vec<String> {
    let mut names = Vec::new();
    let dir = profile_directory();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return names;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            names.push(stem.to_string());
        }
    }
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitised_like_the_reference() {
        assert_eq!(sanitize_profile_name("Elite Dangerous"), "Elite Dangerous");
        assert_eq!(sanitize_profile_name("a/b:c*d"), "a_b_c_d");
        assert_eq!(sanitize_profile_name("keep-_ me 1"), "keep-_ me 1");
        assert_eq!(sanitize_profile_name(""), "profile");
    }

    #[test]
    fn override_directory_is_honoured() {
        std::env::set_var("X52PRO_DATA", "C:/tmp/x52test");
        assert_eq!(
            profile_directory(),
            PathBuf::from("C:/tmp/x52test/profiles")
        );
        std::env::remove_var("X52PRO_DATA");
    }
}
