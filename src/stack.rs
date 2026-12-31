use crate::{
    discord::{DiscordIpc, Handshake, HandshakeError},
    engine::{
        Shared, activity_signature, build_with_templates, generic_profile, track_focus, unix_now,
    },
    models::{ActivityPayload, AppProfile, Config, ProjectMode, Usage, today_seconds},
    win32::{ForegroundApp, foreground_app, open_windows},
};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Also used to seed the per-entry editor. Keep the normal app profile
/// separate so an edit or a reset can never change single-app presence.
pub fn default_profile(config: &Config, exe: &str) -> AppProfile {
    let mut profile = generic_profile(exe);
    if let Some(saved) = config.find_profile(exe) {
        if config.rpc_stack.use_profiles {
            return saved.clone();
        }
        profile.display_name = saved.app_name().to_owned();
    }
    profile
}

struct Target {
    id: String,
    pid: u32,
    activity: ActivityPayload,
}

#[derive(Default)]
struct Schedule {
    // All open apps keep their own clock, including those waiting for a turn.
    started: BTreeMap<String, i64>,
    turn: Option<(String, i64)>,
}

impl Schedule {
    fn plan(
        &mut self,
        config: &Config,
        windows: &BTreeMap<String, ForegroundApp>,
        usage: &Usage,
        now: i64,
    ) -> Vec<Target> {
        let stack = &config.rpc_stack;
        let mut active: Vec<_> = stack
            .entries
            .iter()
            .zip(stack.activity_types())
            .filter(|(e, _)| e.enabled)
            .filter_map(|(entry, kind)| {
                let key = entry.executable.to_ascii_lowercase();
                let app = windows.get(&key)?;
                let start = *self.started.entry(key.clone()).or_insert(now);
                Some((key, entry, app, start, kind))
            })
            .collect();
        self.started
            .retain(|key, _| active.iter().any(|a| &a.0 == key));
        if stack.rotate && !active.is_empty() {
            let index = if let Some((key, since)) = &self.turn
                && let Some(index) = active.iter().position(|a| &a.0 == key)
            {
                if now - since >= i64::from(stack.interval_seconds.clamp(15, 600)) {
                    (index + 1) % active.len()
                } else {
                    index
                }
            } else {
                0
            };
            let selected = active.swap_remove(index);
            if self.turn.as_ref().is_none_or(|(key, _)| key != &selected.0) {
                self.turn = Some((selected.0.clone(), now));
            }
            active = vec![selected];
        } else {
            self.turn = None;
        }
        active
            .into_iter()
            .map(|(_, entry, app, start, kind)| {
                let mut profile = entry
                    .custom_profile
                    .clone()
                    .unwrap_or_else(|| default_profile(config, &app.executable));
                profile.executable = app.executable.clone();
                if entry.custom_profile.is_none() && !stack.use_profiles {
                    profile.project_mode = ProjectMode::AppOnly;
                }
                let (id, pid) = if stack.rotate {
                    (&config.discord_application_id, std::process::id())
                } else {
                    (&entry.application_id, app.pid)
                };
                let today = today_seconds(usage, &app.executable);
                let mut activity = build_with_templates(
                    &profile,
                    app,
                    today,
                    (now - start).max(0) as u64,
                    start,
                    entry.custom_profile.is_none(),
                );
                activity.activity_type = kind as u8;
                Target {
                    id: id.clone(),
                    pid,
                    activity,
                }
            })
            .collect()
    }
}

struct Connection {
    ipc: DiscordIpc,
    connecting: Option<Handshake>,
    failure: Option<(Instant, HandshakeError)>,
    pid: u32,
    signature: String,
    sent: i64,
    ping: i64,
}

impl Connection {
    fn ensure_connected(&mut self, id: &str) -> Result<(), String> {
        if self.ipc.is_connected() {
            return Ok(());
        }
        if let Some((retry_at, error)) = &self.failure
            && Instant::now() < *retry_at
        {
            return Err(error.to_string());
        }
        let pending = self.connecting.get_or_insert_with(|| Handshake::start(id));
        let Some(result) = pending.poll() else {
            return Err("Connecting to Discord…".into());
        };
        self.connecting = None;
        match result {
            Ok(ipc) => {
                self.ipc = ipc;
                self.failure = None;
                self.signature.clear();
                Ok(())
            }
            Err(error) => {
                // A changed Application ID gets a new connection immediately.
                let delay = if error == HandshakeError::InvalidId {
                    300
                } else {
                    10
                };
                let message = error.to_string();
                self.failure = Some((Instant::now() + Duration::from_secs(delay), error));
                Err(message)
            }
        }
    }

    fn publish(&mut self, target: &Target, now: i64) -> Result<(), String> {
        self.ensure_connected(&target.id)?;
        let signature = activity_signature(&target.activity);
        if signature != self.signature && (self.signature.is_empty() || now - self.sent >= 4) {
            self.ipc
                .set_activity_for(self.pid, Some(&target.activity))
                .map_err(|e| e.to_string())?;
            self.signature = signature;
            self.sent = now;
            self.ping = now;
        } else if now - self.ping >= 15 {
            self.ipc.ping().map_err(|e| e.to_string())?;
            self.ping = now;
        }
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if self.ipc.is_connected() {
            let _ = self.ipc.set_activity_for(self.pid, None);
        }
    }
}

#[derive(Default)]
pub struct Runtime {
    schedule: Schedule,
    connections: BTreeMap<String, Connection>,
}

impl Runtime {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn tick(&mut self, config: &Config, shared: &Shared, ticks: &mut u32) -> String {
        let stack = &config.rpc_stack;
        if let Err(message) = stack.validate(&config.discord_application_id) {
            self.clear();
            return message.into();
        }
        let titles: Vec<_> = stack
            .entries
            .iter()
            .filter(|e| {
                e.enabled
                    && e.custom_profile
                        .as_ref()
                        .map_or(stack.use_profiles, AppProfile::uses_window_title)
            })
            .map(|e| e.executable.as_str())
            .collect();
        let Ok(windows) = open_windows(&titles) else {
            self.clear();
            return "Stack: unable to read open windows".into();
        };
        if let Some(app) = foreground_app()
            && stack
                .entries
                .iter()
                .any(|e| e.enabled && e.executable.eq_ignore_ascii_case(&app.executable))
        {
            track_focus(shared, &app.executable, ticks);
        }
        let now = unix_now();
        let targets = self
            .schedule
            .plan(config, &windows, &shared.usage.lock().unwrap(), now);
        // Dropping a connection clears precisely the PID it last published for.
        self.connections
            .retain(|id, c| targets.iter().any(|t| &t.id == id && t.pid == c.pid));
        if targets.is_empty() {
            return "Stack: waiting for a selected app to open".into();
        }
        let mut errors = Vec::new();
        for target in &targets {
            let client = self
                .connections
                .entry(target.id.clone())
                .or_insert_with(|| Connection {
                    ipc: DiscordIpc::new(),
                    connecting: None,
                    failure: None,
                    pid: target.pid,
                    signature: String::new(),
                    sent: 0,
                    ping: 0,
                });
            if let Err(err) = client.publish(target, now) {
                errors.push(format!("{}: {err}", target.activity.name));
            }
        }
        if let Some(first) = errors.first() {
            format!(
                "Stack: {}/{} sent · {first}",
                targets.len() - errors.len(),
                targets.len()
            )
        } else if stack.rotate {
            format!("Rotating · {}", targets[0].activity.name)
        } else {
            format!(
                "Stack: {} sent · {}",
                targets.len(),
                targets
                    .iter()
                    .map(|t| t.activity.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ActivityType, StackEntry};

    fn setup() -> (Config, BTreeMap<String, ForegroundApp>) {
        let mut config = Config {
            discord_application_id: "101".into(),
            ..Default::default()
        };
        config.rpc_stack.enabled = true;
        let mut windows = BTreeMap::new();
        for (name, pid, id) in [("Code", 42, "102"), ("chrome", 54, "103")] {
            config.rpc_stack.entries.push(StackEntry {
                executable: name.into(),
                application_id: id.into(),
                enabled: true,
                activity_type: None,
                custom_profile: None,
            });
            windows.insert(
                name.to_ascii_lowercase(),
                ForegroundApp {
                    hwnd: Default::default(),
                    executable: name.into(),
                    title: "Private - Visual Studio Code".into(),
                    pid,
                },
            );
        }
        (config, windows)
    }

    #[test]
    fn existing_stacks_send_separate_types_and_usage() {
        let (config, windows) = setup();
        let json = serde_json::to_string(&config).unwrap();
        assert!(!json.contains("ActivityType"));
        let mut config: Config = serde_json::from_str(&json).unwrap();
        let mut schedule = Schedule::default();
        let mut usage = Usage::new();
        crate::models::add_seconds(&mut usage, "Code", 180);
        crate::models::add_seconds(&mut usage, "chrome", 480);
        let targets = schedule.plan(&config, &windows, &usage, 100);
        let first = serde_json::to_value(&targets[0].activity).unwrap();
        let second = serde_json::to_value(&targets[1].activity).unwrap();
        assert_eq!(first["type"], 0);
        assert_eq!(second["type"], 3);
        assert_eq!(first["state"], "3m today");
        assert_eq!(second["state"], "8m today");
        assert_ne!(targets[0].pid, targets[1].pid);
        assert_ne!(targets[0].id, targets[1].id);
        config.rpc_stack.entries[1].activity_type = Some(ActivityType::Listening);
        let updated = schedule.plan(&config, &windows, &usage, 120);
        assert_eq!(
            serde_json::to_value(&updated[1].activity).unwrap()["type"],
            2
        );
        assert_ne!(
            activity_signature(&targets[1].activity),
            activity_signature(&updated[1].activity)
        );
        assert_eq!(updated[1].activity.timestamps.start, 100);
        assert_eq!(
            activity_signature(&targets[0].activity),
            activity_signature(&updated[0].activity)
        );
    }

    #[test]
    fn music_and_manual_choices_reserve_playing_correctly() {
        use ActivityType::*;
        let (mut config, windows) = setup();
        let stack = &mut config.rpc_stack;
        stack.entries[0].executable = "Spotify".into();
        assert_eq!(stack.activity_types(), [Listening, Playing]);
        stack.entries[0].executable = "Code".into();
        stack.entries[1].activity_type = Some(Playing);
        assert_eq!(stack.activity_types(), [Watching, Playing]);
        stack.entries[0].activity_type = Some(Playing);
        assert!(stack.validate("101").is_err());
        stack.rotate = true;
        assert!(stack.validate("101").is_ok());
        stack.rotate = false;
        stack.entries[0].activity_type = Some(Competing);
        let saved: Config = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(saved.rpc_stack.activity_types(), [Competing, Playing]);
        let targets = Schedule::default().plan(&saved, &windows, &Usage::new(), 100);
        assert_eq!(
            serde_json::to_value(&targets[0].activity).unwrap()["type"],
            5
        );
    }

    #[test]
    fn individual_settings_follow_the_app_in_both_modes() {
        let (mut config, windows) = setup();
        let original = config.find_profile("Code").unwrap().clone();
        let mut code = default_profile(&config, "Code");
        code.display_name = "My editor".into();
        code.details_template = "Editing {auto}".into();
        code.state_template = "Session: {session}".into();
        code.large_image = "editor-art".into();
        config.rpc_stack.entries[0].custom_profile = Some(code);
        let mut browser = default_profile(&config, "chrome");
        browser.details_template = "Reading".into();
        browser.state_template = "".into();
        config.rpc_stack.entries[1].custom_profile = Some(browser);
        let mut saved: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        let mut schedule = Schedule::default();
        let usage = Usage::new();
        let targets = schedule.plan(&saved, &windows, &usage, 100);
        assert_eq!(targets[0].activity.name, "My editor");
        assert_eq!(
            targets[0].activity.details.as_deref(),
            Some("Editing Private")
        );
        assert_eq!(
            targets[0]
                .activity
                .assets
                .as_ref()
                .unwrap()
                .large_image
                .as_deref(),
            Some("editor-art")
        );
        assert_eq!(targets[1].activity.details.as_deref(), Some("Reading"));
        assert!(targets[1].activity.state.is_none());
        assert!(!activity_signature(&targets[1].activity).contains("Private"));
        saved.rpc_stack.entries.swap(0, 1);
        saved.rpc_stack.rotate = true;
        saved.rpc_stack.use_profiles = true;
        assert_eq!(
            schedule.plan(&saved, &windows, &usage, 130)[0]
                .activity
                .details
                .as_deref(),
            Some("Reading")
        );
        let rotated = schedule.plan(&saved, &windows, &usage, 160);
        assert_eq!(rotated[0].activity.state.as_deref(), Some("Session: 1m"));
        assert_eq!(rotated[0].id, "101");
        saved.rpc_stack.entries[1].custom_profile = None;
        assert_eq!(
            schedule.plan(&saved, &windows, &usage, 162)[0]
                .activity
                .details
                .as_deref(),
            Some("Coding in Private")
        );
        assert_eq!(saved.find_profile("Code"), Some(&original));
    }

    #[test]
    fn customizing_a_label_never_opts_into_project_sharing() {
        let (mut config, windows) = setup();
        let mut profile = default_profile(&config, "Code");
        profile.display_name = "Quiet editor".into();
        assert!(!profile.uses_window_title());
        config.rpc_stack.entries[0].custom_profile = Some(profile);
        let targets = Schedule::default().plan(&config, &windows, &Usage::new(), 100);
        assert_eq!(
            targets[0].activity.details.as_deref(),
            Some("Using Quiet editor")
        );
        assert!(!activity_signature(&targets[0].activity).contains("Private"));
    }

    #[test]
    fn simultaneous_tracks_open_pids_and_protects_titles() {
        let (mut config, mut windows) = setup();
        let mut schedule = Schedule::default();
        let usage = Usage::new();
        let both = schedule.plan(&config, &windows, &usage, 100);
        assert_eq!(
            both.iter()
                .map(|t| (t.id.as_str(), t.pid))
                .collect::<Vec<_>>(),
            [("102", 42), ("103", 54)]
        );
        assert!(
            both.iter()
                .all(|t| !activity_signature(&t.activity).contains("Private"))
        );
        config.rpc_stack.use_profiles = true;
        windows.remove("chrome");
        let one = schedule.plan(&config, &windows, &usage, 110);
        assert_eq!(one.len(), 1);
        assert_eq!(
            one[0].activity.details.as_deref(),
            Some("Coding in Private")
        );
        assert_eq!(one[0].activity.timestamps.start, 100);
        config.rpc_stack.entries[0].enabled = false;
        assert!(schedule.plan(&config, &windows, &usage, 120).is_empty());
    }

    #[test]
    fn rotation_uses_one_client_and_skips_closed_apps() {
        let (mut config, mut windows) = setup();
        config.rpc_stack.rotate = true;
        let mut schedule = Schedule::default();
        for (when, expected) in [
            (100, "Visual Studio Code"),
            (129, "Visual Studio Code"),
            (130, "Google Chrome"),
            (160, "Visual Studio Code"),
        ] {
            let plan = schedule.plan(&config, &windows, &Usage::new(), when);
            assert_eq!(plan.len(), 1);
            assert_eq!(plan[0].id, "101");
            assert_eq!(plan[0].activity.name, expected);
            assert_eq!(plan[0].activity.timestamps.start, 100);
        }
        windows.remove("code");
        assert_eq!(
            schedule.plan(&config, &windows, &Usage::new(), 162)[0]
                .activity
                .name,
            "Google Chrome"
        );
    }

    #[test]
    fn old_configs_default_off_and_invalid_stacks_fail_closed() {
        let (mut config, _) = setup();
        let mut old = serde_json::to_value(&config).unwrap();
        old.as_object_mut().unwrap().remove("RpcStack");
        assert!(
            !serde_json::from_value::<Config>(old)
                .unwrap()
                .rpc_stack
                .enabled
        );
        let s = &mut config.rpc_stack;
        assert!(s.validate("").is_ok());
        s.entries[1].application_id = "102".into();
        assert!(s.validate("").is_err());
        s.entries[1].enabled = false;
        assert!(s.validate("").is_ok());
        s.rotate = true;
        assert!(s.validate("").is_err());
        assert!(s.validate("101").is_ok());
    }
}
