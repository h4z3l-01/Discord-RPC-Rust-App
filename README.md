# AppPresence

Show what you're working on in Discord, from the workspace open in VS Code to the project on your video timeline.

AppPresence runs in the Windows system tray and updates your Discord Rich Presence as you work. Pick one app, follow the active window, or share several activities with their own text, artwork, and timers.

**Windows x64** · **Built with Rust** · **Single executable** · **Made by M4KAII**

<p align="center">
  <img src="stack-types.png" width="46%" alt="RPC Stack showing Affinity and VirtualBox with separate activity types">
  <img src="heart.png" width="46%" alt="Little friend settings with a kitten and a custom star in place of the heart">
</p>

## Quick start

You'll need **Discord Desktop** running on Windows and a Discord **Application ID**. You can run `AppPresence.exe` directly without installing Rust.

1. Download `AppPresence.exe` from the repository's **Releases** section, or [build it from source](#build-from-source).
2. Open AppPresence and go to **Presence**. Click **Create an application in the Discord Developer Portal** to open the [New Application form](https://discord.com/developers/applications?new_application=true).
3. Give the application a name, select **Create**, then copy the **Application ID** from **General Information**.
4. Paste the ID into AppPresence. Choose **Single app** and select an open application.
5. Click **Save changes**, bring the selected app into focus, and check your Discord profile.

> [!IMPORTANT]
> AppPresence only needs the numeric Application ID. Never enter a bot token, client secret, or password.

After setup, double-click the tray icon to reopen settings. Enable **Presence → Start with Windows** to launch quietly in the tray when you sign in.

## Choose what to share

| Mode | What happens |
| --- | --- |
| **Single app** | Share one selected app while it has focus. |
| **Keep RPC active until the app closes** | Keep that app's timer running when you switch windows, minimize it, or go idle. Closing its last detectable window clears the activity. |
| **Follow foreground app** | Change your presence as you switch between apps. |
| **RPC Stack** | Share multiple open apps together or rotate through them. This takes priority over the Presence tab. |

The elapsed timer shows how long a session has been running. Daily usage counts only the time an app has focus while you're active. Use **Pause** from the tray menu to stop sharing until you resume.


<img width="658" height="758" alt="image" src="https://github.com/user-attachments/assets/cc22c729-489d-47de-81f6-808ac11bedb4" />


## Make each activity your own

In **Profiles**, choose an app and edit **Details** and **State**. For example, if VS Code shows `main.rs - AppPresence - Visual Studio Code`, the template `Coding in {auto}` displays **Coding in AppPresence**.

| Template | Example output |
| --- | --- |
| `Editing {auto}` | Editing Wedding Film v3 |
| `Designing {auto}` | Designing Poster.psd |
| `Using {app}` | Using Blender |
| `{session} this session` | 42m this session |
| `{today} today` | 2h 14m today |

`{auto}` detects a project, workspace, or file from the window title or selected document tab. `{project}` also supports a custom title regex with a named `(?<project>...)` capture. `{title}` uses the full window title.

Project detection defaults to **Auto**. Choose **Editor** for an unrecognized editor or **App only** to hide titles and project names. Some editors expose only their application name.

For Discord artwork, upload images under **Rich Presence → Art Assets** in the Developer Portal. Enter the matching keys in the profile's **Large image key** and **Small image key** fields.


<img width="658" height="765" alt="image" src="https://github.com/user-attachments/assets/199aee0f-c6ad-4e6a-9001-ad0da092c165" />


## Share multiple activities

Open **RPC Stack**, choose **Add an open app** for each entry, then select a mode:

- **Together** sends separate activities simultaneously. Each enabled app needs a different valid Discord Application ID. Use **Edit → Check ID** to verify one without publishing an activity.
- **Rotate** uses one shared Application ID and cycles through open apps every 15–600 seconds.

Choose **Edit** beside any app to customize its activity type, templates, project detection, and images independently. Check the rows you want to share, enable **RPC Stack**, and click **Save changes**.

For a game and a music player, try **Playing** and **Listening**. You can also choose **Watching**, **Competing**, or **Auto**. Discord controls which activities appear on your profile and may show only one Playing activity. The sent count tells you how many requests Discord accepted.


<img width="659" height="773" alt="image" src="https://github.com/user-attachments/assets/8a6800be-8a23-4486-9500-9751dcf777f2" />



## Customize the window

- **Appearance:** Choose from five illustrated themes, customize colors and rounded corners, or add a wallpaper with adjustable blur and shading.
- **Little friend:** Keep the kitten perched above the window or replace it with your own image or animated GIF. Adjust its size, position, and opacity without moving the settings panel.
- **Heart image:** Click **Change heart…** to give your friend a separate picture or animated GIF. Click **Use heart** to restore the original.

Custom pictures load from their saved file paths. Keep the original files in place.


<img width="654" height="769" alt="image" src="https://github.com/user-attachments/assets/206c5070-7b9c-4814-8c16-5df4043b15dc" /> <img width="655" height="761" alt="image" src="https://github.com/user-attachments/assets/732b96b4-1107-4a7a-92b8-823fb1ad6628" />



## Privacy and local data

AppPresence uses window titles and, where available, selected document tabs to detect projects. It doesn't read the contents of your documents. Review your templates before sharing: file names, project names, and browser tabs can appear on Discord, including from minimized windows.

Settings and usage are stored in `%LOCALAPPDATA%\AppPresence\`:

| File | Contents |
| --- | --- |
| `config.json` | Application IDs, profiles, stack settings, appearance, and local image paths |
| `usage.json` | Daily usage totals for each app |

Keep these files private when sharing a build or reporting an issue.

## Troubleshooting

- **Nothing appears on Discord:** Make sure Discord Desktop is running, activity sharing is enabled, and the selected app has focus. Try **Presence → Test presence**.
- **Only one stacked activity appears:** Check that both apps are open and enabled, use different valid IDs, and have compatible activity types. Look at the full Discord profile. If you have only one ID, use **Rotate**.
- **The project name is missing:** Try **Editor** mode and `Editing {auto}`. If the editor exposes neither a useful title nor a document tab, AppPresence may only show the app name.

## Build from source

Install the [Rust MSVC toolchain](https://rustup.rs/), Visual Studio Build Tools with **Desktop development with C++**, and the Windows SDK. From the repository root, run:

```powershell
.\release.ps1 -Test
.\dist\AppPresence.exe
```

The script runs the tests, builds the standalone executable, and writes `AppPresence.exe.sha256` to the repository root. The Windows build is unsigned, so SmartScreen may display a warning. If a checksum is published with the release, compare it with `Get-FileHash .\AppPresence.exe -Algorithm SHA256` before running the download.

Third-party notices are available in [THIRD-PARTY.txt](THIRD-PARTY.txt) and under **Appearance → Save third-party notices…**.


The art used in the prints is Mimi from Typh!
