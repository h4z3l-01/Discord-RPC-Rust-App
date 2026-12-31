use crate::discord::DiscordIpc;
use crate::models::{
    ActivityPayload, ActivityType, AppProfile, Assets, Config, Timestamps, Usage, add_seconds,
    format_duration, load_usage, save_usage, today_seconds,
};
use crate::win32::{ForegroundApp, foreground_app, idle_time, open_windows};
use crate::{editor, models::ProjectMode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Shared {
    pub config: Mutex<Config>,
    pub usage: Mutex<Usage>,
    pub status: Mutex<String>,
    pub paused: AtomicBool,
    pub clear_requested: AtomicBool,
}

impl Shared {
    pub fn new(config: Config) -> Self {
        Self {
            config: Mutex::new(config),
            usage: Mutex::new(load_usage()),
            status: Mutex::new("starting...".into()),
            paused: AtomicBool::new(false),
            clear_requested: AtomicBool::new(false),
        }
    }

    pub fn status_text(&self) -> String {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

// The RPC session can span time in the background. Daily usage still counts
// only focused, non-idle time. Never use an unrelated foreground title.
fn resolve_app(
    config: &Config,
    foreground: Option<ForegroundApp>,
    idle: bool,
    find_open: impl FnOnce(&str) -> Option<ForegroundApp>,
) -> Result<(ForegroundApp, bool), String> {
    let keep = config.keep_single_app_open();
    if idle && !keep {
        return Err("Idle (presence cleared)".into());
    }
    let selected = &config.selected_executable;
    if let Some(app) = foreground
        && (config.follow_any_app || app.executable.eq_ignore_ascii_case(selected))
    {
        return Ok((app, !idle));
    }
    if config.follow_any_app {
        return Err("No foreground window".into());
    }
    if selected.is_empty() {
        return Err("Choose an open app in Presence".into());
    }
    if keep && let Some(app) = find_open(selected) {
        return Ok((app, false));
    }
    Err(format!("Waiting for {selected}"))
}

pub fn spawn(shared: Arc<Shared>, on_status: impl Fn(String) + Send + 'static) {
    std::thread::spawn(move || {
        let mut ipc = DiscordIpc::new();
        let mut current_app_id = String::new();
        let mut last_signature = String::new();
        let mut active_exe = String::new();
        let mut session_start = unix_now();
        let mut last_ping = Instant::now();
        let mut was_active = false;
        let mut ticks_since_save = 0u32;
        let mut stack = crate::stack::Runtime::default();

        loop {
            std::thread::sleep(Duration::from_secs(2));

            let paused = shared.paused.load(Ordering::Relaxed);
            let clear = shared.clear_requested.swap(false, Ordering::Relaxed);
            let config = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            if paused || clear || !config.rpc_stack.enabled {
                stack.clear();
            }
            if paused || clear || config.rpc_stack.enabled {
                if was_active {
                    let _ = ipc.set_activity(None);
                    was_active = false;
                    active_exe.clear();
                    last_signature.clear();
                }
                ipc.disconnect();
                let status = if paused {
                    "Paused".into()
                } else if clear {
                    "Presence cleared".into()
                } else if idle_time()
                    > Duration::from_secs(config.idle_timeout_seconds.max(5) as u64)
                {
                    stack.clear();
                    "Idle (presence cleared)".into()
                } else {
                    stack.tick(&config, &shared, &mut ticks_since_save)
                };
                set_status(&shared, &on_status, &status);
                continue;
            }
            if config.discord_application_id != current_app_id {
                current_app_id = config.discord_application_id.clone();
                ipc.disconnect();
                last_signature.clear();
            }

            if !ipc.is_connected() {
                if !ipc.connect(&current_app_id) {
                    last_signature.clear();
                    set_status(
                        &shared,
                        &on_status,
                        &format!(
                            "Discord: {}",
                            ipc.last_error.as_deref().unwrap_or("not connected")
                        ),
                    );
                    continue;
                }
                last_signature.clear();
            }

            if last_ping.elapsed() > Duration::from_secs(15) {
                if let Err(err) = ipc.ping() {
                    set_status(&shared, &on_status, &format!("Discord ping failed: {err}"));
                    continue;
                }
                last_ping = Instant::now();
            }

            let idle_limit = Duration::from_secs(config.idle_timeout_seconds.max(5) as u64);
            let (app, count_usage) =
                match resolve_app(&config, foreground_app(), idle_time() > idle_limit, |exe| {
                    open_windows(&[exe]).ok()?.remove(&exe.to_ascii_lowercase())
                }) {
                    Ok(target) => target,
                    Err(reason) => {
                        deactivate(
                            &shared,
                            &on_status,
                            &mut ipc,
                            &mut was_active,
                            &mut active_exe,
                            &mut last_signature,
                            &reason,
                        );
                        continue;
                    }
                };

            let today = if count_usage {
                track_focus(&shared, &app.executable, &mut ticks_since_save)
            } else {
                today_seconds(&shared.usage.lock().unwrap(), &app.executable)
            };

            if !was_active || !active_exe.eq_ignore_ascii_case(&app.executable) {
                session_start = unix_now();
                active_exe = app.executable.clone();
            }

            let profile = config
                .find_profile(&app.executable)
                .cloned()
                .unwrap_or_else(|| generic_profile(&app.executable));
            let session_seconds = (unix_now() - session_start).max(0) as u64;
            let payload = build_activity(&profile, &app, today, session_seconds, session_start);
            let signature = activity_signature(&payload);

            if signature != last_signature {
                if let Err(err) = ipc.set_activity(Some(&payload)) {
                    set_status(&shared, &on_status, &format!("Discord error: {err}"));
                    continue;
                }
                last_signature = signature;
            }

            was_active = true;
            set_status(
                &shared,
                &on_status,
                &format!(
                    "{}  ·  {}",
                    payload.name,
                    payload.details.as_deref().unwrap_or("")
                ),
            );
        }
    });
}

fn deactivate(
    shared: &Arc<Shared>,
    on_status: &impl Fn(String),
    ipc: &mut DiscordIpc,
    was_active: &mut bool,
    active_exe: &mut String,
    last_signature: &mut String,
    message: &str,
) {
    if *was_active {
        let _ = ipc.set_activity(None);
        *was_active = false;
        last_signature.clear();
    }
    active_exe.clear();
    set_status(shared, on_status, message);
}

fn set_status(shared: &Arc<Shared>, on_status: &impl Fn(String), status: &str) {
    if let Ok(mut slot) = shared.status.lock() {
        *slot = status.to_string();
    }
    on_status(status.to_string());
}

pub(crate) fn track_focus(shared: &Shared, exe: &str, ticks: &mut u32) -> u64 {
    let mut usage = shared.usage.lock().unwrap();
    add_seconds(&mut usage, exe, 2);
    *ticks += 1;
    if *ticks >= 15 {
        let _ = save_usage(&usage);
        *ticks = 0;
    }
    today_seconds(&usage, exe)
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn generic_profile(executable: &str) -> AppProfile {
    AppProfile {
        executable: executable.into(),
        display_name: pretty_name(executable),
        project_mode: ProjectMode::Auto,
        title_pattern: String::new(),
        details_template: "Using {app}".into(),
        state_template: "{today} today".into(),
        large_image: String::new(),
        small_image: String::new(),
    }
}

fn pretty_name(executable: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = executable.chars().collect();
    for (i, ch) in chars.iter().enumerate() {
        if i > 0 && ch.is_ascii_uppercase() && chars[i - 1].is_ascii_lowercase() {
            out.push(' ');
        }
        out.push(*ch);
    }
    out
}

pub(crate) fn build_activity(
    profile: &AppProfile,
    app: &ForegroundApp,
    today: u64,
    session_seconds: u64,
    session_start: i64,
) -> ActivityPayload {
    build_with_templates(profile, app, today, session_seconds, session_start, true)
}

/// Stack overrides are explicit templates. Even "Using {app}" should remain
/// literal unless the user includes a title or project variable.
pub(crate) fn build_with_templates(
    profile: &AppProfile,
    app: &ForegroundApp,
    today: u64,
    session_seconds: u64,
    session_start: i64,
    auto_details: bool,
) -> ActivityPayload {
    let private = profile.project_mode == ProjectMode::AppOnly;
    let read_title = !private && (auto_details || profile.uses_window_title());
    let title = if read_title { &app.title } else { "" };
    let detected = read_title && editor::is_editor(profile, title);
    let wants_auto = !private
        && (profile.details_template.contains("{auto}")
            || profile.state_template.contains("{auto}"));
    let mut project = editor::project(profile, title);
    let mut auto = if wants_auto {
        editor::auto_project(profile, title)
    } else {
        String::new()
    };
    // Both fields should use the same snapshot of the selected document tab.
    if ((detected && project.is_empty()) || (wants_auto && auto.is_empty()))
        && let Some(tab) = crate::win32::selected_document(app)
    {
        let name = editor::clean(&tab);
        if detected && project.is_empty() {
            project = name.clone();
        }
        if wants_auto && auto.is_empty() {
            auto = name;
        }
    }
    let automatic = auto_details
        && profile.details_template == "Using {app}"
        && !profile.state_template.contains("{project}")
        && !wants_auto;
    let details_template = if private
        || (auto.is_empty() && profile.details_template.contains("{auto}"))
        || (detected && project.is_empty() && profile.details_template.contains("{project}"))
    {
        "Using {app}"
    } else if detected && automatic && !project.is_empty() {
        "Editing {project}"
    } else {
        &profile.details_template
    };
    let details = truncate(
        render(
            details_template,
            profile,
            title,
            &project,
            &auto,
            today,
            session_seconds,
        ),
        128,
    );
    let state = truncate(
        render(
            if private || (auto.is_empty() && profile.state_template.contains("{auto}")) {
                "{today} today"
            } else {
                &profile.state_template
            },
            profile,
            title,
            &project,
            &auto,
            today,
            session_seconds,
        ),
        128,
    );
    let assets = if profile.large_image.trim().is_empty() && profile.small_image.trim().is_empty() {
        None
    } else {
        Some(Assets {
            large_image: blank_to_none(&profile.large_image),
            large_text: Some(profile.app_name().to_string()),
            small_image: blank_to_none(&profile.small_image),
        })
    };
    ActivityPayload {
        name: profile.app_name().to_string(),
        activity_type: ActivityType::Playing as u8,
        details: blank_to_none(&details),
        state: blank_to_none(&state),
        timestamps: Timestamps {
            start: session_start,
        },
        assets,
    }
}

pub(crate) fn activity_signature(payload: &ActivityPayload) -> String {
    format!(
        "{}|{}|{:?}|{:?}|{}|{:?}|{:?}",
        payload.name,
        payload.activity_type,
        payload.details,
        payload.state,
        payload.timestamps.start,
        payload
            .assets
            .as_ref()
            .and_then(|a| a.large_image.as_deref()),
        payload
            .assets
            .as_ref()
            .and_then(|a| a.small_image.as_deref())
    )
}

fn render(
    template: &str,
    profile: &AppProfile,
    title: &str,
    project: &str,
    auto: &str,
    today: u64,
    session_seconds: u64,
) -> String {
    // Expand the template once. Braces in a detected filename are literal.
    static VARIABLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\{(app|title|project|auto|today|session)\}").unwrap()
    });
    let replacement = VARIABLE.replace_all(template, |caps: &regex::Captures<'_>| match &caps[1] {
        "app" => profile.app_name().to_owned(),
        "title" => title.to_owned(),
        "project" => project.to_owned(),
        "auto" => auto.to_owned(),
        "today" => format_duration(today),
        "session" => format_duration(session_seconds),
        _ => unreachable!(),
    });
    replacement.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn blank_to_none(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.trim().to_string())
    }
}

fn truncate(value: String, max: usize) -> String {
    if value.chars().count() <= max {
        value
    } else {
        value.chars().take(max - 1).collect::<String>() + "…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(exe: &str) -> ForegroundApp {
        ForegroundApp {
            hwnd: Default::default(),
            executable: exe.into(),
            title: format!("{exe} document"),
            pid: 23,
        }
    }

    #[test]
    fn auto_variable_uses_workspace_and_project_keeps_custom_capture() {
        let mut profile = generic_profile("Code");
        profile.title_pattern = r"^(?<project>.+?) - ".into();
        profile.details_template = "Editing {auto}".into();
        profile.state_template = "{project} in {auto} · {session}".into();
        let mut app = window("Code");
        app.title = "main.rs - My Workspace - Visual Studio Code".into();
        let result = build_activity(&profile, &app, 0, 120, 123);
        assert_eq!(result.details.as_deref(), Some("Editing My Workspace"));
        assert_eq!(
            result.state.as_deref(),
            Some("main.rs in My Workspace · 2m")
        );
        profile.project_mode = ProjectMode::AppOnly;
        let hidden = build_activity(&profile, &app, 60, 120, 123);
        assert_eq!(hidden.details.as_deref(), Some("Using Code"));
        assert_eq!(hidden.state.as_deref(), Some("1m today"));
    }

    #[test]
    fn auto_variable_handles_unrecognized_editors_missing_titles_and_literal_braces() {
        let mut profile = generic_profile("MyTool");
        profile.details_template = "Editing {auto}".into();
        let mut app = window("MyTool");
        app.title = r"D:\Private\Cut {today} - My Tool".into();
        let details =
            |p: &AppProfile, a: &ForegroundApp| build_activity(p, a, 60, 20, 123).details.unwrap();
        assert_eq!(details(&profile, &app), "Editing Cut {today}");
        app.title = "My Tool".into();
        assert_eq!(details(&profile, &app), "Using My Tool");
        profile.details_template = "Using {app}".into();
        profile.state_template = "Editing {auto}".into();
        app.title = "Draft - My Tool".into();
        let result = build_activity(&profile, &app, 60, 20, 123);
        assert_eq!(result.details.as_deref(), Some("Using My Tool"));
        assert_eq!(result.state.as_deref(), Some("Editing Draft"));
    }

    #[test]
    fn auto_project_preserves_custom_text_and_respects_privacy() {
        let mut profile = generic_profile("Affinity");
        profile.title_pattern = "Editing".into();
        let mut app = window("Affinity");
        app.title = "Illustration.afdesign @ 42%*".into();
        let details = |p: &AppProfile| build_activity(p, &app, 0, 0, 123).details.unwrap();
        assert_eq!(details(&profile), "Editing Illustration.afdesign");
        profile.details_template = "Drawing {project}".into();
        assert_eq!(details(&profile), "Drawing Illustration.afdesign");
        profile.project_mode = ProjectMode::AppOnly;
        assert_eq!(details(&profile), "Using Affinity");
        let mut empty = window("Affinity");
        empty.title = "Affinity".into();
        assert_eq!(
            build_activity(&generic_profile("Affinity"), &empty, 0, 0, 123)
                .details
                .as_deref(),
            Some("Using Affinity")
        );
    }

    #[test]
    fn keep_open_shares_only_selected_app_until_last_window_closes() {
        let config = Config {
            selected_executable: "Code".into(),
            keep_rpc_while_open: true,
            ..Config::default()
        };
        let (_, count) = resolve_app(&config, Some(window("code")), false, |_| panic!()).unwrap();
        assert!(count);
        for foreground in [Some(window("Browser")), None] {
            let (app, count) =
                resolve_app(&config, foreground, false, |exe| Some(window(exe))).unwrap();
            assert_eq!(app.title, "Code document");
            assert!(!count);
        }
        let (_, count) = resolve_app(&config, Some(window("Code")), true, |_| panic!()).unwrap();
        assert!(!count);
        assert!(resolve_app(&config, None, true, |_| Some(window("Code"))).is_ok());
        assert!(resolve_app(&config, Some(window("Browser")), false, |_| None).is_err());
        assert!(resolve_app(&config, None, false, |_| None).is_err());
    }

    #[test]
    fn old_settings_and_follow_mode_stay_focus_only() {
        let mut json = serde_json::to_value(Config::default()).unwrap();
        json.as_object_mut().unwrap().remove("KeepRpcWhileOpen");
        let mut config: Config = serde_json::from_value(json).unwrap();
        config.selected_executable = "Code".into();
        assert!(resolve_app(&config, Some(window("Browser")), false, |_| panic!()).is_err());
        config.keep_rpc_while_open = true;
        config.follow_any_app = true;
        let (app, _) = resolve_app(&config, Some(window("Browser")), false, |_| panic!()).unwrap();
        assert_eq!(app.executable, "Browser");
        assert!(resolve_app(&config, Some(window("Browser")), true, |_| panic!()).is_err());
    }
}
