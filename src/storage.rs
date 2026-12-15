//! All file I/O for the app. The on-disk formats are shared with the Qt
//! implementation and must stay compatible:
//!
//! - `settings.ini`: Qt `QSettings` INI layout.
//! - `state.json`: `{ phase, cycle, remainingMs, savedAt }`.
//! - `stats.json`: `{ "YYYY-MM-DD": count }` using the local date.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::timer::{PersistedState, Phase, Settings};

/// The embedded completion chime, unpacked to the cache directory because the
/// audio players need a real file path.
const CHIME: &[u8] = include_bytes!("../assets/chime.wav");

/// The embedded app icon, unpacked to the cache directory because notification
/// daemons load the icon from a real file path.
const ICON: &[u8] = include_bytes!("../assets/pond-focus.png");

#[derive(Clone, Debug)]
pub struct Storage {
    pub config_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl Storage {
    pub fn new() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let config_base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        let cache_base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".cache")))
            .unwrap_or_else(|| PathBuf::from("."));
        Storage {
            config_dir: config_base.join("pond-focus"),
            cache_dir: cache_base.join("pond-focus"),
        }
    }

    #[cfg(test)]
    pub fn at(config_dir: PathBuf, cache_dir: PathBuf) -> Self {
        Storage {
            config_dir,
            cache_dir,
        }
    }

    fn settings_path(&self) -> PathBuf {
        self.config_dir.join("settings.ini")
    }

    fn state_path(&self) -> PathBuf {
        self.config_dir.join("state.json")
    }

    fn stats_path(&self) -> PathBuf {
        self.config_dir.join("stats.json")
    }

    pub fn load_settings(&self) -> Settings {
        let text = match fs::read_to_string(self.settings_path()) {
            Ok(text) => text,
            Err(_) => return Settings::default(),
        };
        parse_settings(&text).clamped()
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        let settings = settings.clone().clamped();
        let text = format!(
            "[durations]\nfocus={}\nshortBreak={}\nlongBreak={}\ninterval={}\n\
             \n[behavior]\nautoAdvance={}\nsound={}\nraiseOnComplete={}\nblur={}\nmotion={}\n",
            settings.focus_minutes,
            settings.short_break_minutes,
            settings.long_break_minutes,
            settings.interval,
            qt_bool(settings.auto_advance),
            qt_bool(settings.sound),
            qt_bool(settings.raise_on_complete),
            qt_bool(settings.blur),
            qt_bool(settings.motion),
        );
        write_atomic(&self.settings_path(), text.as_bytes())
    }

    /// Reads the persisted timer snapshot. Old or partially written files are
    /// treated as absent rather than an error; the timer then starts fresh.
    pub fn load_state(&self) -> Option<PersistedState> {
        let bytes = fs::read(self.state_path()).ok()?;
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        let object = value.as_object()?;
        let phase = object
            .get("phase")
            .and_then(Value::as_str)
            .map(Phase::from_name)
            .unwrap_or(Phase::Focus);
        let cycle = object.get("cycle").and_then(Value::as_f64).unwrap_or(0.0) as u32;
        let remaining_ms = object
            .get("remainingMs")
            .and_then(Value::as_f64)
            .unwrap_or(-1.0) as i64;
        Some(PersistedState {
            phase,
            cycle,
            remaining_ms,
        })
    }

    pub fn save_state(&self, state: PersistedState) -> io::Result<()> {
        self.save_state_at(state, &utc_now())
    }

    pub fn save_state_at(&self, state: PersistedState, saved_at: &str) -> io::Result<()> {
        #[derive(Serialize)]
        struct StateFile<'a> {
            cycle: u32,
            phase: &'a str,
            #[serde(rename = "remainingMs")]
            remaining_ms: i64,
            #[serde(rename = "savedAt")]
            saved_at: &'a str,
        }
        let file = StateFile {
            cycle: state.cycle,
            phase: state.phase.name(),
            remaining_ms: state.remaining_ms,
            saved_at,
        };
        let mut text = serde_json::to_string_pretty(&file).expect("state serializes");
        text.push('\n');
        write_atomic(&self.state_path(), text.as_bytes())
    }

    pub fn load_stats(&self) -> Stats {
        let Ok(bytes) = fs::read(self.stats_path()) else {
            return Stats::default();
        };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
            return Stats::default();
        };
        let mut stats = Stats::default();
        if let Some(object) = value.as_object() {
            for (date, count) in object {
                if let Some(count) = count.as_u64() {
                    stats.days.insert(date.clone(), count as u32);
                }
            }
        }
        stats
    }

    pub fn save_stats(&self, stats: &Stats) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(&stats.days).expect("stats serialize");
        text.push('\n');
        write_atomic(&self.stats_path(), text.as_bytes())
    }

    /// Unpacks the embedded chime into the cache directory and returns its
    /// path, or `None` if the cache is not writable.
    pub fn chime_path(&self) -> Option<PathBuf> {
        self.unpack("chime.wav", CHIME)
    }

    /// Unpacks the embedded app icon into the cache directory and returns its
    /// path, or `None` if the cache is not writable.
    pub fn icon_path(&self) -> Option<PathBuf> {
        self.unpack("pond-focus.png", ICON)
    }

    fn unpack(&self, name: &str, bytes: &[u8]) -> Option<PathBuf> {
        let path = self.cache_dir.join(name);
        if fs::metadata(&path).map(|meta| meta.len()).ok() == Some(bytes.len() as u64) {
            return Some(path);
        }
        fs::create_dir_all(&self.cache_dir).ok()?;
        write_atomic(&path, bytes).ok()?;
        Some(path)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    days: BTreeMap<String, u32>,
}

impl Stats {
    pub fn count(&self, date: &str) -> u32 {
        self.days.get(date).copied().unwrap_or(0)
    }

    pub fn increment(&mut self, date: &str) -> u32 {
        let count = self.days.entry(date.to_string()).or_insert(0);
        *count += 1;
        *count
    }

    pub fn clear(&mut self) {
        self.days.clear();
    }
}

pub fn today_key() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn utc_now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn qt_bool(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn parse_settings(text: &str) -> Settings {
    let mut settings = Settings::default();
    let mut section = String::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().trim_matches('"');
        match (section.as_str(), key) {
            ("durations", "focus") => {
                if let Ok(minutes) = value.parse::<u32>() {
                    settings.focus_minutes = minutes;
                }
            }
            ("durations", "shortBreak") => {
                if let Ok(minutes) = value.parse::<u32>() {
                    settings.short_break_minutes = minutes;
                }
            }
            ("durations", "longBreak") => {
                if let Ok(minutes) = value.parse::<u32>() {
                    settings.long_break_minutes = minutes;
                }
            }
            ("durations", "interval") => {
                if let Ok(interval) = value.parse::<u32>() {
                    settings.interval = interval;
                }
            }
            ("behavior", "autoAdvance") => {
                if let Some(on) = parse_bool(value) {
                    settings.auto_advance = on;
                }
            }
            ("behavior", "sound") => {
                if let Some(on) = parse_bool(value) {
                    settings.sound = on;
                }
            }
            ("behavior", "raiseOnComplete") => {
                if let Some(on) = parse_bool(value) {
                    settings.raise_on_complete = on;
                }
            }
            ("behavior", "blur") => {
                if let Some(on) = parse_bool(value) {
                    settings.blur = on;
                }
            }
            ("behavior", "motion") => {
                if let Some(on) = parse_bool(value) {
                    settings.motion = on;
                }
            }
            _ => {}
        }
    }
    settings
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut temp = path.to_path_buf();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "pond-focus".to_string());
    temp.set_file_name(format!(".{name}.tmp"));
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage() -> (tempfile::TempDir, Storage) {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::at(dir.path().join("config"), dir.path().join("cache"));
        (dir, storage)
    }

    #[test]
    fn settings_defaults_when_missing() {
        let (_dir, storage) = storage();
        let settings = storage.load_settings();
        assert_eq!(settings.focus_minutes, 25);
        assert_eq!(settings.short_break_minutes, 5);
        assert_eq!(settings.long_break_minutes, 15);
        assert_eq!(settings.interval, 4);
        assert!(settings.auto_advance);
        assert!(settings.sound);
        assert!(settings.raise_on_complete);
        assert!(settings.blur);
        assert!(settings.motion);
    }

    #[test]
    fn settings_round_trip_in_qt_layout() {
        let (_dir, storage) = storage();
        let settings = Settings {
            focus_minutes: 50,
            short_break_minutes: 7,
            long_break_minutes: 20,
            interval: 3,
            auto_advance: false,
            sound: false,
            raise_on_complete: true,
            blur: false,
            motion: true,
        };
        storage.save_settings(&settings).unwrap();
        let text = fs::read_to_string(storage.settings_path()).unwrap();
        assert_eq!(
            text,
            "[durations]\nfocus=50\nshortBreak=7\nlongBreak=20\ninterval=3\n\n\
             [behavior]\nautoAdvance=false\nsound=false\nraiseOnComplete=true\nblur=false\nmotion=true\n"
        );
        assert_eq!(storage.load_settings(), settings);
    }

    #[test]
    fn settings_tolerate_qt_variants_and_clamp() {
        let (_dir, storage) = storage();
        fs::create_dir_all(&storage.config_dir).unwrap();
        fs::write(
            storage.settings_path(),
            "[durations]\nfocus=999\nshortBreak=0\nlongBreak=500\ninterval=0\n\
             [behavior]\nautoAdvance=1\nsound=no\nraiseOnComplete=yes\n",
        )
        .unwrap();
        let settings = storage.load_settings();
        assert_eq!(settings.focus_minutes, 180);
        assert_eq!(settings.short_break_minutes, 1);
        assert_eq!(settings.long_break_minutes, 120);
        assert_eq!(settings.interval, 1);
        assert!(settings.auto_advance);
        assert!(!settings.sound);
        assert!(settings.raise_on_complete);
        // Legacy file without the effect keys: both keep their true defaults.
        assert!(settings.blur);
        assert!(settings.motion);
    }

    #[test]
    fn settings_parse_qt_bools_for_blur_and_motion() {
        let (_dir, storage) = storage();
        fs::create_dir_all(&storage.config_dir).unwrap();
        fs::write(storage.settings_path(), "[behavior]\nblur=no\nmotion=1\n").unwrap();
        let settings = storage.load_settings();
        assert!(!settings.blur);
        assert!(settings.motion);
    }

    #[test]
    fn state_round_trip_matches_qt_shape() {
        let (_dir, storage) = storage();
        let state = PersistedState {
            phase: Phase::ShortBreak,
            cycle: 2,
            remaining_ms: 90_000,
        };
        storage
            .save_state_at(state, "2026-12-14T14:32:50Z")
            .unwrap();
        let text = fs::read_to_string(storage.state_path()).unwrap();
        assert!(text.contains("\"phase\": \"shortBreak\""));
        assert!(text.contains("\"cycle\": 2"));
        assert!(text.contains("\"remainingMs\": 90000"));
        assert!(text.contains("\"savedAt\": \"2026-12-14T14:32:50Z\""));
        assert_eq!(storage.load_state(), Some(state));
    }

    #[test]
    fn state_reads_qt_float_remaining_and_unknown_phase() {
        let (_dir, storage) = storage();
        fs::create_dir_all(&storage.config_dir).unwrap();
        fs::write(
            storage.state_path(),
            r#"{"cycle":1.0,"phase":"bogus","remainingMs":1499999.5,"savedAt":"x"}"#,
        )
        .unwrap();
        let state = storage.load_state().unwrap();
        assert_eq!(state.phase, Phase::Focus);
        assert_eq!(state.cycle, 1);
        assert_eq!(state.remaining_ms, 1_499_999);
    }

    #[test]
    fn state_missing_or_corrupt_is_none() {
        let (_dir, storage) = storage();
        assert_eq!(storage.load_state(), None);
        fs::create_dir_all(&storage.config_dir).unwrap();
        fs::write(storage.state_path(), "not json").unwrap();
        assert_eq!(storage.load_state(), None);
    }

    #[test]
    fn stats_increment_and_round_trip() {
        let (_dir, storage) = storage();
        let mut stats = storage.load_stats();
        assert_eq!(stats.count("2026-12-14"), 0);
        assert_eq!(stats.increment("2026-12-14"), 1);
        assert_eq!(stats.increment("2026-12-14"), 2);
        assert_eq!(stats.increment("2026-12-15"), 1);
        storage.save_stats(&stats).unwrap();
        let loaded = storage.load_stats();
        assert_eq!(loaded.count("2026-12-14"), 2);
        assert_eq!(loaded.count("2026-12-15"), 1);
        stats.clear();
        storage.save_stats(&stats).unwrap();
        assert_eq!(storage.load_stats().count("2026-12-14"), 0);
    }

    #[test]
    fn stats_ignore_unknown_values() {
        let (_dir, storage) = storage();
        fs::create_dir_all(&storage.config_dir).unwrap();
        fs::write(
            storage.stats_path(),
            r#"{"2026-12-14": 3, "2026-12-15": "oops"}"#,
        )
        .unwrap();
        let stats = storage.load_stats();
        assert_eq!(stats.count("2026-12-14"), 3);
        assert_eq!(stats.count("2026-12-15"), 0);
    }

    #[test]
    fn chime_is_unpacked_once() {
        let (_dir, storage) = storage();
        let path = storage.chime_path().unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), CHIME.len() as u64);
        let second = storage.chime_path().unwrap();
        assert_eq!(path, second);
    }

    #[test]
    fn icon_is_unpacked_once() {
        let (_dir, storage) = storage();
        let path = storage.icon_path().unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), ICON.len() as u64);
        let second = storage.icon_path().unwrap();
        assert_eq!(path, second);
    }
}
