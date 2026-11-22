//! What GodShell keeps between sessions, in `settings.json` in the config folder.

use std::path::PathBuf;

use serde_json::{Value, json};

/// Commands kept in the history.
pub const MAX_HISTORY: usize = 2000;
/// Smallest window that is still usable, in pixels.
pub const MIN_SIZE: (f32, f32) = (560.0, 360.0);

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub dark: bool,
    pub font_size: f32,
    pub history: Vec<String>,
    /// Size of the window when not maximized; `None` when never seen so.
    pub size: Option<(f32, f32)>,
    pub maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: true,
            font_size: 14.0,
            history: Vec::new(),
            size: None,
            maximized: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        file()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| parse(&text))
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = file() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let value = json!({
            "dark": self.dark,
            "font_size": self.font_size,
            "history": self.history,
            "size": self.size.map(|(w, h)| [w, h]),
            "maximized": self.maximized,
        });
        // Not worth an error message: the next session just starts with the defaults.
        let _ = std::fs::write(path, value.to_string());
    }
}

fn parse(text: &str) -> Settings {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Settings::default();
    };
    let defaults = Settings::default();
    let usable = |value: f64, least: f32| value.is_finite() && (f64::from(least)..=20_000.0).contains(&value);
    let size = value["size"].as_array().and_then(|size| match size[..] {
        [Value::Number(ref w), Value::Number(ref h)] => {
            let (w, h) = (w.as_f64()?, h.as_f64()?);
            (usable(w, MIN_SIZE.0) && usable(h, MIN_SIZE.1)).then_some((w as f32, h as f32))
        }
        _ => None,
    });
    let mut history: Vec<String> = value["history"]
        .as_array()
        .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let extra = history.len().saturating_sub(MAX_HISTORY);
    history.drain(..extra);
    Settings {
        dark: value["dark"].as_bool().unwrap_or(defaults.dark),
        font_size: value["font_size"]
            .as_f64()
            .map_or(defaults.font_size, |size| (size as f32).clamp(9.0, 32.0)),
        history,
        size,
        maximized: value["maximized"].as_bool().unwrap_or(false),
    }
}

/// `%APPDATA%\GodShell\settings.json`, or `~/.config/godshell/settings.json`.
fn file() -> Option<PathBuf> {
    let dir = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?).join(crate::APP_NAME)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".config")))?
            .join("godshell")
    };
    Some(dir.join("settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects_a_broken_size() {
        let settings = parse(r#"{"dark":false,"font_size":16,"history":["ls","cd"],"size":[1200,800],"maximized":true}"#);
        assert!(!settings.dark);
        assert_eq!(settings.font_size, 16.0);
        assert_eq!(settings.history, ["ls", "cd"]);
        assert_eq!(settings.size, Some((1200.0, 800.0)));
        assert!(settings.maximized);
        assert_eq!(parse(r#"{"size":[64,64]}"#).size, None);
        assert_eq!(parse("not json"), Settings::default());
    }
}
