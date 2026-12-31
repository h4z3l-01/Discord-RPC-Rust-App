use crate::models::{AppProfile, ProjectMode, default_profiles};
use regex::Regex;
use std::sync::LazyLock;

static BUILTINS: LazyLock<Vec<AppProfile>> = LazyLock::new(default_profiles);
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[-–—|•]\s+").unwrap());
static ZOOM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*(?:@|at)\s*\d+(?:[.,]\d+)?\s*%.*$").unwrap());
static SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:\s*(?:\[(?:modified|read.only|unsaved|imported|exported|recovered)\]|\((?:modified|running|debugging|read.only|workspace|unsaved)\)|[*●•]))+$"
).unwrap()
});
static FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\.(?:af|afphoto|afdesign|afpub|psd|psb|ai|indd|kra|xcf|clip|pdn|svg|png|jpe?g|webp|bmp|tiff?|blend|fig|prproj|aepx?|drp|veg|kdenlive|mlt|osp|wfp|fcpxml|slnx?|code-workspace|csproj|rs|py|jsx?|tsx?|java|cs|cpp|c|h|go|rb|kt|lua|html|css|php|swift|json|xml|md|txt|docx?|xlsx?|pptx?)(?:$|[\s*\]\)])"
).unwrap()
});
static PROJECT_FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\.(?:afphoto|afdesign|afpub|psd|psb|indd|kra|xcf|pdn|blend|prproj|aepx?|drp|veg|kdenlive|mlt|osp|wfp|slnx?|code-workspace|csproj)(?:$|[\s*\]\)])"
).unwrap()
});
static BRANDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
    r"(?i)^(?:adobe )?(?:visual studio(?: code)?(?: - insiders)?|microsoft visual studio|code - insiders|cursor|windsurf|vscodium|",
    r"sublime text|pycharm|intellij idea|webstorm|phpstorm|goland|rider|rustrover|clion|android studio|zed|notepad\+*|",
    r"premiere pro|after effects|davinci resolve(?: studio)?|vegas pro|capcut|kdenlive|shotcut|openshot(?: video editor)?|(?:wondershare )?filmora|",
    r"photoshop|illustrator|indesign|affinity(?: photo| designer| publisher)?|krita|gimp|gnu image manipulation program|inkscape|",
    r"paint(?:\.net)?|clip studio paint|blender|figma|audacity|reaper|fl studio|ableton live|unity|godot(?: engine)?|unreal editor|",
    r"(?:microsoft )?(?:word|excel|powerpoint))(?:\s+(?:cc|pro|community|professional|ultimate|edition|studio|\d[\d.]*))*$"
)).unwrap()
});

fn known(exe: &str) -> bool {
    matches!(
        exe,
        "code"
            | "code - insiders"
            | "vscodium"
            | "codium"
            | "cursor"
            | "windsurf"
            | "zed"
            | "devenv"
            | "sublime_text"
            | "notepad++"
            | "notepad"
            | "nvim-qt"
            | "gvim"
            | "idea64"
            | "pycharm64"
            | "webstorm64"
            | "phpstorm64"
            | "goland64"
            | "rider64"
            | "rustrover64"
            | "clion64"
            | "studio64"
            | "eclipse"
            | "premierepro"
            | "adobe premiere pro"
            | "resolve"
            | "afterfx"
            | "capcut"
            | "kdenlive"
            | "shotcut"
            | "openshot-qt"
            | "filmora"
            | "wondershare filmora"
            | "videopad"
            | "lightworks"
            | "photoshop"
            | "illustrator"
            | "indesign"
            | "affinity"
            | "affinityphoto"
            | "affinitydesigner"
            | "affinitypublisher"
            | "photo"
            | "designer"
            | "publisher"
            | "krita"
            | "inkscape"
            | "paintdotnet"
            | "mspaint"
            | "clipstudiopaint"
            | "blender"
            | "figma"
            | "audacity"
            | "reaper"
            | "fl64"
            | "unity"
            | "godot"
            | "winword"
            | "excel"
            | "powerpnt"
    ) || exe.starts_with("gimp-")
        || exe.starts_with("vegas")
        || exe.ends_with("editor")
}

pub fn is_editor(profile: &AppProfile, title: &str) -> bool {
    match profile.project_mode {
        ProjectMode::AppOnly => false,
        ProjectMode::Editor => true,
        ProjectMode::Auto => {
            let exe = profile.executable.to_ascii_lowercase();
            if matches!(
                exe.as_str(),
                "chrome"
                    | "msedge"
                    | "firefox"
                    | "brave"
                    | "opera"
                    | "explorer"
                    | "discord"
                    | "slack"
                    | "teams"
                    | "obs64"
            ) {
                return false;
            }
            known(&exe)
                || PROJECT_FILE.is_match(title)
                || (FILE.is_match(title)
                    && SEPARATOR.split(title).any(|s| {
                        s.eq_ignore_ascii_case(profile.app_name()) || s.eq_ignore_ascii_case(&exe)
                    }))
        }
    }
}

pub fn document_tab(name: &str) -> bool {
    ZOOM.is_match(name) || FILE.is_match(name)
}

/// Remove editor decorations and directories before putting a name in RPC.
pub fn clean(value: &str) -> String {
    let value = value.trim().trim_start_matches(['*', '●', '•', '○']).trim();
    let value = ZOOM.replace(value, "");
    let value = SUFFIX.replace(&value, "");
    let value = value.trim().trim_matches(['[', ']', '"', '<', '>']);
    let name = value.rsplit(['\\', '/']).next().unwrap_or_default().trim();
    if matches!(
        name.to_ascii_lowercase().as_str(),
        "welcome" | "start page" | "home" | "project manager" | "open" | "save as" | "settings"
    ) {
        String::new()
    } else {
        name.to_owned()
    }
}

fn custom_capture(profile: &AppProfile, title: &str) -> Option<String> {
    let pattern = profile.title_pattern.trim();
    if pattern.is_empty() || !pattern.contains("<project>") {
        return None;
    }
    let re = Regex::new(pattern).ok()?;
    let project = re.captures(title)?.name("project")?.as_str().trim();
    (!project.is_empty()).then(|| project.to_owned())
}

pub fn project(profile: &AppProfile, title: &str) -> String {
    if profile.project_mode == ProjectMode::AppOnly {
        return String::new();
    }
    let editor = is_editor(profile, title);
    // Existing installations store our original expressions. Those only
    // understand app-last titles. An actual user override takes precedence.
    let stock = BUILTINS.iter().any(|p| {
        p.executable.eq_ignore_ascii_case(&profile.executable)
            && p.title_pattern == profile.title_pattern
    });
    if (!editor || !stock)
        && let Some(value) = custom_capture(profile, title)
    {
        return value;
    }
    if !editor {
        return SEPARATOR
            .split(title)
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
    }
    auto_project(profile, title)
}

/// Explicit {auto} templates use editor heuristics even for an unfamiliar
/// executable, independently of the profile's custom {project} capture.
pub fn auto_project(profile: &AppProfile, title: &str) -> String {
    if profile.project_mode == ProjectMode::AppOnly {
        return String::new();
    }
    let title = title.trim().trim_start_matches(['*', '●', '•', '○']).trim();
    let exe = profile.executable.to_ascii_lowercase();
    let brand = |s: &str| {
        let s = s.trim().trim_matches('*').trim();
        s.eq_ignore_ascii_case(profile.app_name())
            || s.eq_ignore_ascii_case(&exe)
            || BRANDS.is_match(s)
    };
    if brand(title) || title.is_empty() {
        return String::new();
    }
    if exe == "blender"
        && let Some((_, path)) = title.split_once('[')
        && let Some((file, _)) = path.split_once(']')
    {
        return clean(file);
    }
    let title = title.strip_suffix(" - Insiders").unwrap_or(title);
    let mut parts: Vec<_> = SEPARATOR.split(title).collect();
    while parts.first().is_some_and(|s| brand(s)) {
        parts.remove(0);
    }
    while parts.last().is_some_and(|s| brand(s)) {
        parts.pop();
    }
    if parts.is_empty() {
        return String::new();
    }
    if parts.len() > 1 {
        // VS Code and its forks display file → workspace → product.
        if matches!(
            exe.as_str(),
            "code" | "code - insiders" | "cursor" | "windsurf" | "vscodium" | "codium" | "zed"
        ) {
            let workspace = parts.last().unwrap().split(" [").next().unwrap_or_default();
            return clean(workspace);
        }
        // JetBrains products usually show project → file → product.
        if matches!(
            exe.as_str(),
            "idea64"
                | "pycharm64"
                | "webstorm64"
                | "phpstorm64"
                | "goland64"
                | "rider64"
                | "rustrover64"
                | "clion64"
                | "studio64"
        ) {
            return clean(if FILE.is_match(parts[0]) {
                parts[1]
            } else {
                parts[0]
            });
        }
    }
    // Preserve separators that are part of the document name.
    let start = title.find(parts[0]).unwrap_or(0);
    let last = parts.last().unwrap();
    let end = title.rfind(last).unwrap_or(start) + last.len();
    clean(&title[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::generic_profile;
    #[test]
    fn editor_titles() {
        for (exe, title, expected) in [
            (
                "Code",
                "● main.rs - AppPresence [WSL: Ubuntu] - Visual Studio Code",
                "AppPresence",
            ),
            ("Cursor", "app.ts — Space Station — Cursor", "Space Station"),
            (
                "idea64",
                "Night Sky – Main.java – IntelliJ IDEA",
                "Night Sky",
            ),
            ("devenv", "Moon (Running) - Microsoft Visual Studio", "Moon"),
            (
                "Adobe Premiere Pro",
                r"Adobe Premiere Pro 2026 - D:\Clips\Summer.prproj *",
                "Summer.prproj",
            ),
            (
                "Resolve",
                "DaVinci Resolve Studio 20 - Travel Diary",
                "Travel Diary",
            ),
            (
                "AfterFX",
                r"Adobe After Effects 2025 - C:\Private\Intro.aep *",
                "Intro.aep",
            ),
            ("Photoshop", "Poster.psd @ 66.7% (RGB/8) *", "Poster.psd"),
            (
                "Affinity",
                "Illustration.afdesign @ 45%*",
                "Illustration.afdesign",
            ),
            (
                "blender",
                r"Blender* [C:\Work\Studio.blend]",
                "Studio.blend",
            ),
            ("Krita", "*Stars - Night.kra - Krita", "Stars - Night.kra"),
            ("Affinity", "Affinity", ""),
            ("Code", "Welcome - Visual Studio Code", ""),
        ] {
            let profile = BUILTINS
                .iter()
                .find(|p| p.executable == exe)
                .cloned()
                .unwrap_or_else(|| generic_profile(exe));
            assert_eq!(project(&profile, title), expected, "{exe}: {title}");
        }
    }
    #[test]
    fn custom_patterns_and_manual_modes() {
        let mut p = generic_profile("OtherApp");
        assert!(!is_editor(&p, "Meeting - OtherApp"));
        p.project_mode = ProjectMode::Editor;
        assert_eq!(project(&p, "Draft - OtherApp"), "Draft");
        p.title_pattern = r"Document: (?<project>[^|]+)".into();
        assert_eq!(project(&p, "Document: My file | notes"), "My file");
        p.project_mode = ProjectMode::AppOnly;
        assert_eq!(project(&p, "Document: My file | notes"), "");
        assert!(document_tab("Illustration @ 100%*"));
        assert_eq!(clean("<Untitled> @ 75%*"), "Untitled");
        assert!(!document_tab("Layers"));
    }
}
