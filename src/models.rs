use chrono::Local;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ProjectMode {
    #[default]
    Auto,
    Editor,
    AppOnly,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AppProfile {
    pub executable: String,
    pub display_name: String,
    #[serde(default)]
    pub project_mode: ProjectMode,
    #[serde(default)]
    pub title_pattern: String,
    pub details_template: String,
    pub state_template: String,
    #[serde(default)]
    pub large_image: String,
    #[serde(default)]
    pub small_image: String,
}

impl AppProfile {
    pub fn uses_window_title(&self) -> bool {
        self.project_mode != ProjectMode::AppOnly
            && ["{auto}", "{project}", "{title}"]
                .iter()
                .any(|key| self.details_template.contains(key) || self.state_template.contains(key))
    }

    pub fn app_name(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.executable
        } else {
            &self.display_name
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "PascalCase")]
pub struct ThemeConfig {
    pub scene: String,
    pub accent: String,
    pub background: String,
    pub panel: String,
    pub text: String,
    pub opacity: f32,
    pub rounding: f32,
    pub wallpaper_path: String,
    pub wallpaper_fit: String,
    pub wallpaper_dim: f32,
    pub wallpaper_blur: u8,
    pub friend_enabled: bool,
    pub friend_image_path: String,
    pub heart_image_path: String,
    pub friend_scale: f32,
    pub friend_opacity: f32,
    pub friend_corner: String,
    pub friend_reactions: bool,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            scene: "Blush".into(),
            accent: "#EF91BB".into(),
            background: "#FFE5F0".into(),
            panel: "#FFFAFD".into(),
            text: "#503853".into(),
            opacity: 0.94,
            rounding: 16.0,
            wallpaper_path: String::new(),
            wallpaper_fit: "Cover".into(),
            wallpaper_dim: 0.12,
            wallpaper_blur: 0,
            friend_enabled: true,
            friend_image_path: String::new(),
            heart_image_path: String::new(),
            friend_scale: 1.0,
            friend_opacity: 1.0,
            friend_corner: "Left".into(),
            friend_reactions: true,
        }
    }
}

/// The four types Discord accepts for SET_ACTIVITY. Store names in the
/// settings file and send the corresponding numeric value over Discord IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum ActivityType {
    Playing = 0,
    Listening = 2,
    Watching = 3,
    Competing = 5,
}

impl ActivityType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Playing => "Playing",
            Self::Listening => "Listening",
            Self::Watching => "Watching",
            Self::Competing => "Competing",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StackEntry {
    pub executable: String,
    pub application_id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_type: Option<ActivityType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_profile: Option<AppProfile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct RpcStack {
    pub enabled: bool,
    pub rotate: bool,
    pub interval_seconds: u32,
    pub use_profiles: bool,
    pub entries: Vec<StackEntry>,
}

impl Default for RpcStack {
    fn default() -> Self {
        Self {
            enabled: false,
            rotate: false,
            interval_seconds: 30,
            use_profiles: false,
            entries: Vec::new(),
        }
    }
}

pub fn valid_application_id(id: &str) -> bool {
    id.parse::<u64>()
        .is_ok_and(|n| n > 0 && n.to_string() == id)
}

impl RpcStack {
    /// Resolve Auto once for the whole list. Keep assignments stable through
    /// minimize, close and reopen, and reserve Playing for an explicit choice.
    pub fn activity_types(&self) -> Vec<ActivityType> {
        use ActivityType::*;
        let mut playing_taken = !self.rotate
            && self
                .entries
                .iter()
                .any(|e| e.enabled && e.activity_type == Some(Playing));
        self.entries
            .iter()
            .map(|entry| {
                if let Some(kind) = entry.activity_type {
                    return kind;
                }
                match entry.executable.to_ascii_lowercase().as_str() {
                    "spotify" | "musicbee" | "foobar2000" | "applemusic" | "itunes" | "tidal"
                    | "deezer" | "aimp" | "winamp" | "youtube music" => Listening,
                    "vlc" | "mpv" | "mpc-hc" | "mpc-hc64" | "plex" | "netflix" => Watching,
                    _ if playing_taken => Watching,
                    _ => {
                        if entry.enabled && !self.rotate {
                            playing_taken = true;
                        }
                        Playing
                    }
                }
            })
            .collect()
    }

    pub fn validate(&self, main_id: &str) -> Result<(), &'static str> {
        if !self.enabled {
            return Ok(());
        }
        let mut apps = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        let mut playing = false;
        for entry in self.entries.iter().filter(|e| e.enabled) {
            if entry.executable.is_empty() || !apps.insert(entry.executable.to_ascii_lowercase()) {
                return Err("Choose a different app for each row.");
            }
            if !self.rotate {
                if entry.activity_type == Some(ActivityType::Playing) {
                    if playing {
                        return Err(
                            "Only one Playing entry in Together. Choose Auto for the others.",
                        );
                    }
                    playing = true;
                }
                if !valid_application_id(&entry.application_id) {
                    return Err("Enter a numeric ID for each enabled app.");
                }
                if !ids.insert(&entry.application_id) {
                    return Err("Each enabled app needs a different ID.");
                }
            }
        }
        if apps.is_empty() {
            return Err("Add and enable at least one app.");
        }
        if self.rotate && !valid_application_id(main_id) {
            return Err("Enter a numeric ID for rotation.");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Config {
    pub discord_application_id: String,
    pub idle_timeout_seconds: u32,
    pub follow_any_app: bool,
    #[serde(default)]
    pub keep_rpc_while_open: bool,
    pub selected_executable: String,
    pub profiles: Vec<AppProfile>,
    #[serde(default)]
    pub rpc_stack: RpcStack,
    #[serde(default)]
    pub theme: ThemeConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            discord_application_id: String::new(),
            idle_timeout_seconds: 60,
            follow_any_app: false,
            keep_rpc_while_open: false,
            selected_executable: String::new(),
            profiles: default_profiles(),
            rpc_stack: RpcStack::default(),
            theme: ThemeConfig::default(),
        }
    }
}

impl Config {
    pub fn keep_single_app_open(&self) -> bool {
        self.keep_rpc_while_open && !self.follow_any_app && !self.rpc_stack.enabled
    }

    pub fn find_profile(&self, executable: &str) -> Option<&AppProfile> {
        self.profiles
            .iter()
            .find(|p| p.executable.eq_ignore_ascii_case(executable))
    }
}

fn profile(exe: &str, display: &str, pattern: &str, details: &str, state: &str) -> AppProfile {
    AppProfile {
        executable: exe.into(),
        display_name: display.into(),
        project_mode: ProjectMode::Auto,
        title_pattern: pattern.into(),
        details_template: details.into(),
        state_template: state.into(),
        large_image: exe.to_lowercase(),
        small_image: String::new(),
    }
}

pub fn default_profiles() -> Vec<AppProfile> {
    vec![
        profile(
            "PremierePro",
            "Adobe Premiere Pro",
            r"^(?<project>.+?)\s*[–—-]\s*Adobe Premiere Pro",
            "Editing {project}",
            "{today} in Premiere Pro",
        ),
        profile(
            "Resolve",
            "DaVinci Resolve",
            r"^(?<project>.+?)\s*[–—-]\s*DaVinci Resolve",
            "Editing {project}",
            "{today} in Resolve",
        ),
        profile(
            "AfterFX",
            "Adobe After Effects",
            r"^(?<project>.+?)\s*[–—-]\s*Adobe After Effects",
            "Motion design: {project}",
            "{today} in After Effects",
        ),
        profile(
            "Photoshop",
            "Adobe Photoshop",
            r"^(?<project>.+?)\s*@\s*\d+",
            "Designing {project}",
            "{today} in Photoshop",
        ),
        profile(
            "blender",
            "Blender",
            r"^(?<project>.+?)\s*[-–—]\s*Blender",
            "3D work: {project}",
            "{today} in Blender",
        ),
        profile(
            "Code",
            "Visual Studio Code",
            r"^(?<project>.+?)\s*[-–—]\s*Visual Studio Code",
            "Coding in {project}",
            "{today} in VS Code",
        ),
        profile(
            "devenv",
            "Visual Studio",
            r"^(?<project>.+?)\s*[-–—]\s*Microsoft Visual Studio",
            "Developing {project}",
            "{today} in Visual Studio",
        ),
        profile(
            "WINWORD",
            "Microsoft Word",
            r"^(?<project>.+?)\s*[-–—]\s*Word",
            "Writing {project}",
            "{today} in Word",
        ),
        profile(
            "EXCEL",
            "Microsoft Excel",
            r"^(?<project>.+?)\s*[-–—]\s*Excel",
            "Working on {project}",
            "{today} in Excel",
        ),
        profile(
            "obs64",
            "OBS Studio",
            r"^(?<project>.+?)\s*[-–—]\s*OBS Studio",
            "Streaming: {project}",
            "{today} in OBS",
        ),
        profile(
            "chrome",
            "Google Chrome",
            r"^(?<project>.+?)\s*[-–—]\s*Google Chrome",
            "Browsing {project}",
            "{today} in Chrome",
        ),
        profile(
            "msedge",
            "Microsoft Edge",
            r"^(?<project>.+?)\s*[-–—]\s*Microsoft Edge",
            "Browsing {project}",
            "{today} in Edge",
        ),
        profile(
            "firefox",
            "Mozilla Firefox",
            r"^(?<project>.+?)\s*[-–—]\s*Mozilla Firefox",
            "Browsing {project}",
            "{today} in Firefox",
        ),
    ]
}

pub type Usage = std::collections::HashMap<String, std::collections::HashMap<String, u64>>;

pub fn storage_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join("AppData")
                .join("Local")
        });
    base.join("AppPresence")
}

pub fn load_config() -> Config {
    let path = storage_dir().join("config.json");
    // Don't overwrite an unreadable or newer settings file on launch.
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let config = Config::default();
            let _ = save_config(&config);
            config
        }
        Err(_) => Config::default(),
    }
}

fn save_json(name: &str, value: &impl Serialize) -> std::io::Result<()> {
    let dir = storage_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(tmp);
    })
}

pub fn save_config(config: &Config) -> std::io::Result<()> {
    save_json("config.json", config)
}

pub fn load_usage() -> Usage {
    let path = storage_dir().join("usage.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save_usage(usage: &Usage) -> std::io::Result<()> {
    save_json("usage.json", usage)
}

pub fn today_key() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn today_seconds(usage: &Usage, executable: &str) -> u64 {
    usage
        .get(&today_key())
        .and_then(|apps| apps.get(executable))
        .copied()
        .unwrap_or(0)
}

pub fn add_seconds(usage: &mut Usage, executable: &str, seconds: u64) {
    let day = today_key();
    *usage
        .entry(day)
        .or_default()
        .entry(executable.to_string())
        .or_insert(0) += seconds;
}

pub fn format_duration(seconds: u64) -> String {
    if seconds < 60 {
        if seconds < 5 {
            "just started".into()
        } else {
            format!("{seconds}s")
        }
    } else {
        let minutes = seconds / 60;
        if minutes < 60 {
            format!("{minutes}m")
        } else {
            format!("{}h {}m", minutes / 60, minutes % 60)
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ActivityPayload {
    pub name: String,
    #[serde(rename = "type")]
    pub activity_type: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    pub timestamps: Timestamps,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<Assets>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Timestamps {
    pub start: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Assets {
    #[serde(rename = "large_image", skip_serializing_if = "Option::is_none")]
    pub large_image: Option<String>,
    #[serde(rename = "large_text", skip_serializing_if = "Option::is_none")]
    pub large_text: Option<String>,
    #[serde(rename = "small_image", skip_serializing_if = "Option::is_none")]
    pub small_image: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_run_has_no_account_or_local_images() {
        let c = Config::default();
        assert!(c.discord_application_id.is_empty() && c.selected_executable.is_empty());
        assert!(!c.follow_any_app && !c.keep_rpc_while_open);
        assert!(!c.rpc_stack.enabled && c.rpc_stack.entries.is_empty());
        assert!(
            c.theme.friend_image_path.is_empty()
                && c.theme.heart_image_path.is_empty()
                && c.theme.wallpaper_path.is_empty()
        );
    }
    #[test]
    fn application_ids_must_be_numeric() {
        for id in [
            "",
            "0",
            "012",
            "+12",
            "example.secret",
            "18446744073709551616",
        ] {
            assert!(!valid_application_id(id));
        }
        assert!(valid_application_id("123456789"));
    }
}
