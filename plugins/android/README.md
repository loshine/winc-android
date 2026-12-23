# Android

Logcat for [Winc](https://github.com/DEEIX-AI/Winc) that matches Android Studio: same query language, formatting, icons and actions, in the colors of your Winc theme.

The plugin is being built one feature at a time. For now it provides Logcat only.

[简体中文](README.zh-CN.md)

## Opening Logcat

Click **Logcat** in the toolbar, choose it from the project context menu, or run **Android: Open Logcat**. It opens in a terminal tab. Open it again to view another log side by side.

## Queries

| Query | Meaning |
| --- | --- |
| `package:mine` | Apps of the current project |
| `tag:` `package:` `process:` `message:` `line:` | Field contains the text |
| `tag=:` | Exact match |
| `tag~:` | Regular expression |
| `-tag:` | Negation, also with `=` and `~` |
| `level:WARN` | This level or higher |
| `is:crash` `is:stacktrace` `is:firebase` `is:error` | Crashes, stack traces, Firebase, exactly this level |
| `age:5m` | Recent logs, in `s` `m` `h` or `d` |
| `name:Foo` | Names the filter in the history |
| `&` `\|` `( )` | Combine terms |

Without operators, terms for the same field are combined with OR, and different fields with AND. A query that is not valid is matched as plain text.

## Shortcuts

| Keys | Action |
| --- | --- |
| `Tab` / `Esc` | Move to the filter / back to the log |
| `Ctrl+Space` | Suggestions |
| `Ctrl+F`, `F3`, `Shift+F3` | Find, next, previous |
| `Ctrl+L` | Clear |
| `Ctrl+P` | Pause or resume |
| `Ctrl+R` | Restart Logcat, or reload the file |
| `Ctrl+G` | Scroll to the end |
| `Ctrl+T` | Soft-wrap |
| `Ctrl+Y` | Switch between Standard and Compact view |
| `Ctrl+O` | Format menu |
| `Ctrl+S` | Export |
| `Ctrl+C` | Copy the selection; with no selection, press twice to exit |
| `Ctrl+click` or `Alt+click` | Add or remove a tag, package, etc. in the filter |
| `Shift+wheel` | Scroll sideways |

Everything else is in the toolbar on the left and in the context menu.

> Logcat handles the mouse in the log, so copy text selected there with `Ctrl+C`. `⌘C` only copies the Winc terminal's own selection, which you can make by dragging with `Shift` held.

## Requirements

On first use and after updates, the plugin downloads Logcat for your system (about 1.5 MB) from its [GitHub releases](https://github.com/loshine/winc-android/releases) and checks it against the checksums included in the plugin. If the download fails, the terminal shows which file to download yourself and where to put it.

It runs on macOS (Apple silicon and Intel), Linux (x86_64 and ARM64) and Windows (x86_64). It needs **adb** (Android SDK Platform-Tools), looked up in the SDK path setting, `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `local.properties`, the default SDK folders, and `PATH`.

## Settings

* **Android SDK Path**: set this if `adb` is not found.
* **Application ID**: packages matched by `package:mine`, separated by commas. When empty they are detected from build outputs and `build.gradle(.kts)`.

The buffer size, ignored tags and apps, and other Logcat settings are in ⚙ in the Logcat toolbar.

A project opened in Logcat for the first time shows only the logs of its own app (`package:mine`), whose package names are detected.

## Differences from Android Studio

Winc plugins cannot draw their own panels, so Logcat is a full-screen terminal program: dialogs are made of characters, and the font is the terminal's. Level and tag colors come from your Winc theme, so they differ from Android Studio's defaults. Also:

* No split panels. Use Winc's terminal splits.
* No screenshot or screen recording buttons.
* No stack trace retracing with ProGuard/R8 mappings.
* No horizontal scroll bar. Use `Shift+wheel`.
* Only the macOS version has been tested on a real system so far.

## Permissions

The plugin asks to run `sh` (macOS, Linux) and `powershell` (Windows). They run the script that downloads and starts Logcat. Logcat itself starts:

* `adb` to list devices and read logs and processes. It clears logs, or stops, kills or crashes an app, only when you choose that action.
* `winc` to open source files and exported logs.
* The system's open command to open links from the log in your browser.

## License

Copyright 2026 Long Shuai (loshine). Licensed under the [Apache License 2.0](LICENSE). Parts are ported from Android Studio and the IntelliJ Platform, see [LICENSE-THIRD-PARTY.md](LICENSE-THIRD-PARTY.md).
