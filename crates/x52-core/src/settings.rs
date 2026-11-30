// SPDX-License-Identifier: BSD-3-Clause
//!
//! Application settings, persisted next to the profiles.
//!
//! Profiles hold everything that belongs to a controller configuration;
//! `AppSettings` holds the things that belong to the installation and the last
//! session (which profile was active, which mode, which MFD page) so a restart
//! comes back exactly where the user left it.

use std::path::Path;

use serde_json::{json, Value};

use crate::paths;

#[derive(Debug, Clone, PartialEq)]
pub struct AppSettings {
    /// Install a start-with-Windows entry for the panel.
    pub autostart: bool,
    /// Start with the window hidden (tray only).
    pub start_minimized: bool,
    /// Run the USB link check at startup.
    pub verify_link: bool,
    /// Expose a virtual pad. Only meaningful in WinUSB hardware mode.
    pub virtual_joystick: bool,

    pub last_profile: String,
    pub last_mode: i32,
    pub last_page: String,

    /// Save the profile shortly after a change.
    pub autosave: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            autostart: false,
            start_minimized: false,
            verify_link: true,
            // Windows has no uinput; a virtual pad needs ViGEmBus, so this is
            // off unless the user opts into hardware mode.
            virtual_joystick: false,
            last_profile: "Default".to_string(),
            last_mode: 1,
            last_page: "status".to_string(),
            autosave: true,
        }
    }
}

impl AppSettings {
    pub fn to_json(&self) -> Value {
        json!({
            "version": 1,
            "autostart": self.autostart,
            "start_minimized": self.start_minimized,
            "verify_link": self.verify_link,
            "virtual_joystick": self.virtual_joystick,
            "autosave": self.autosave,
            "last_profile": self.last_profile,
            "last_mode": self.last_mode,
            "last_page": self.last_page,
        })
    }

    pub fn to_json_string(&self, indent: usize) -> String {
        if indent == 0 {
            return serde_json::to_string(&self.to_json()).unwrap_or_else(|_| "{}".into());
        }
        serde_json::to_string_pretty(&self.to_json()).unwrap_or_else(|_| "{}".into())
    }

    pub fn from_json_value(j: &Value) -> Option<AppSettings> {
        let obj = j.as_object()?;
        let gb = |k: &str, d: bool| obj.get(k).and_then(Value::as_bool).unwrap_or(d);
        let gs = |k: &str, d: &str| obj.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
        let mut s = AppSettings {
            autostart: gb("autostart", false),
            start_minimized: gb("start_minimized", false),
            verify_link: gb("verify_link", true),
            virtual_joystick: gb("virtual_joystick", false),
            autosave: gb("autosave", true),
            last_profile: gs("last_profile", "Default"),
            last_mode: obj.get("last_mode").and_then(Value::as_i64).unwrap_or(1) as i32,
            last_page: gs("last_page", "status"),
        };
        if !(1..=3).contains(&s.last_mode) {
            s.last_mode = 1;
        }
        Some(s)
    }

    pub fn from_json_string(text: &str) -> Option<AppSettings> {
        let v: Value = serde_json::from_str(text).ok()?;
        Self::from_json_value(&v)
    }

    /// Atomic save: write a temporary file then rename, so a crash never leaves
    /// a truncated settings file.
    pub fn save(&self) -> Result<(), String> {
        let path = paths::settings_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, format!("{}\n", self.to_json_string(2)))
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path)
            .map_err(|e| format!("cannot replace {}: {e}", path.display()))?;
        Ok(())
    }

    pub fn load_from(path: &Path) -> Result<AppSettings, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        AppSettings::from_json_string(&text)
            .ok_or_else(|| format!("invalid settings file {}", path.display()))
    }

    pub fn load() -> Result<AppSettings, String> {
        Self::load_from(&paths::settings_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_reference_except_virtual_pad() {
        let s = AppSettings::default();
        assert!(s.verify_link);
        assert!(s.autosave);
        assert!(!s.autostart);
        assert_eq!(s.last_profile, "Default");
        assert_eq!(s.last_mode, 1);
        assert_eq!(s.last_page, "status");
        // Windows-specific: no uinput, so no virtual pad by default.
        assert!(!s.virtual_joystick);
    }

    #[test]
    fn round_trip() {
        let mut s = AppSettings::default();
        s.autostart = true;
        s.last_mode = 3;
        s.last_profile = "Demo".into();
        let text = s.to_json_string(2);
        let back = AppSettings::from_json_string(&text).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn invalid_mode_is_normalised() {
        let s = AppSettings::from_json_string(r#"{"last_mode": 99}"#).unwrap();
        assert_eq!(s.last_mode, 1);
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(AppSettings::from_json_string("{").is_none());
        assert!(AppSettings::from_json_string("[]").is_none());
    }

    #[test]
    fn save_and_load_are_atomic_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("x52-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("X52PRO_DATA", &dir);
        let mut s = AppSettings::default();
        s.last_page = "custom".into();
        s.save().unwrap();
        let back = AppSettings::load().unwrap();
        assert_eq!(back.last_page, "custom");
        // No temporary file left behind.
        assert!(!paths::settings_path().with_extension("json.tmp").exists());
        std::env::remove_var("X52PRO_DATA");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
