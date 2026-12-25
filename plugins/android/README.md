# Android

Logcat for [Winc](https://github.com/DEEIX-AI/Winc) that matches Android Studio: same query language, formatting, icons and actions, in the colors of your Winc theme.

The plugin is being built one feature at a time. For now it runs apps, and provides Logcat, screenshots and screen recording.

[简体中文](README.zh-CN.md)

## Running your app

Click the project name and choose **Android: Add Run Configuration** in the **Android** submenu once, then choose a variant. It is added to `.winc/run.json` in the project. Then choose it in the run menu of Winc's terminal panel and click the run button, or press `⌃R` (`Shift+F10` on Windows and Linux). Add more variants to switch between them in the menu. The app is built with the project's own Gradle, installed and started.

The configuration contains the location of the plugin and the plugin settings on this computer, so do not commit it. Add it again after changing the settings or if the plugin was moved. Everything else in the file is kept. Once this file exists, Winc no longer lists the commands it detects by itself, so npm scripts and the Gradle and Flutter commands are added when the file is created. Add commands for other languages yourself. Winc's stop button ends the build or closes Logcat, but does not stop the app on the device.

The other fields are optional:

- **Activity or Link to Launch**: the class name of an activity as in the manifest, such as `.DetailActivity`, or a link, such as `app://detail/1`. By default the main activity is launched. An activity must be exported (`android:exported="true"`).
- **Launch Flags**: added to `am start`, such as `--es id '1 2'` to pass a string to the activity.
- **Install Flags**: added to `adb install`, such as `-g` to grant all permissions. With `--user 10` the app is installed for that user, such as a work profile, and is also started, stopped, cleared and uninstalled there.

The configuration is named after the variant and what is launched, and replaces one with the same name. To keep both, for example with different flags, change the `name` in `.winc/run.json` first. You can also edit the fields there, written as `--launch=…`, `--launch-flags=…` and `--install-flags=…`.

**Android: Run App** in the command palette runs the app without a configuration.

Click **Select Device** in the toolbar to choose where the app runs. An emulator that is not running is started when you run the app. With **Auto**, it runs on the only connected device, or on the only emulator if none is connected. If a phone is plugged in but does not allow USB debugging yet, you are told so. A phone connected by both USB and Wi-Fi is used over USB. The dialog always opens with **Auto**, not with the device chosen before.

Choose **All connected devices** to run on every connected device and running emulator at the same time. The app is built once. Devices that do not allow USB debugging yet or are still starting are skipped, and the reason is shown. If it cannot be started on one device, it is still started on the others, and the failures are listed at the end. Logcat shows one device at a time; switch in its device menu.

Run **Android: Select Variant**, also in the project menu (click the project name), to choose the module and variant for **Android: Run App**, building and configurations added with **Auto**. With **Auto**, the default variant of the first app module is used, preferably `:app`.

Both choices are remembered for each project.

The variants are read from Gradle the first time, which may take a minute, and kept from then on. When you have added or changed variants, or switched branches, click **Refresh** in the dialog, or **Sync Project with Gradle Files** in the toolbar, to read them again. Winc closes the dialog; open it again when the terminal says it is done. The dialogs opened from the command palette do not have this button. If the build scripts changed since the last sync, the list says so, but can still be used.

Once the app has started, Logcat opens in the same tab with `package:mine`, including the logs of an app that crashes at once. If Logcat already shows this device for the project, it is used instead of opening another. Turn off **Open Logcat after running** in the plugin settings if you do not want this.

If the build fails, the errors are listed at the end of the output. Use the command **Terminal: Next Error** to go through them. With the focus in the terminal, press Return to open the source. They do not appear in Winc's problems panel, because Winc does not collect problems from commands that run in the terminal. This covers Kotlin, Java, C/C++, resources, manifests and build scripts.

App data is kept. If the installed app has a different signature or a newer version, you are asked before it is uninstalled for all users of the device. Dynamic feature modules are not installed yet.

**Android: Stop App** stops the app you last ran from Winc, on every device it ran on that time. **Android: Restart App**, **Android: Clear App Data** and **Android: Uninstall App** work the same way. They leave the same app alone if another user, such as a work profile, has it too. All of them are in the project menu and the command palette. Restarting does not build or install again. You are asked before data is cleared or the app is uninstalled.

**Android: Build App** builds the selected variant without installing it, and shows where the APK is. **Android: Clean Project** deletes the build output of all modules, and **Android: Rebuild App** does both. They are in the same menus and need no device.

## Opening Logcat

Click **Logcat** in the toolbar, choose it from the project menu, or run **Android: Open Logcat**. It opens in a terminal tab. Open it again to view another log side by side.

The device menu at the top lists connected devices, followed by the emulators you have created. Choose an emulator that is not running to start it. Its log appears as soon as it is connected, and it keeps running after you close Logcat. The device you choose is remembered for each project.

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

## Screenshots and Screen Recording

Click **Screenshot** or **Record Screen** in the status bar, or run **Android: Take Screenshot** or **Android: Record Screen**. Choose the options in the dialog and click **Run**. Logcat does not need to be open. With a single device connected, leave the device on **Auto**.

* **Screenshot** saves a PNG and opens it in your default image app. You can also only save it, or copy it to the clipboard without saving.
* **Record Screen** shows the elapsed time in the terminal. Press `Enter` or `Ctrl+C` there to stop and save. Closing the terminal tab, quitting Winc or starting another recording does the same. The limit is 30 minutes on Android 14 and later, and 3 minutes before that. Emulators use their own recorder by default, which saves WebM and allows 30 minutes on any version. Everything else is saved as MP4.

Files go to your desktop unless you choose another folder. If you select **Remember these values for this project**, the button takes the screenshot or starts recording right away the next time. To change the values, run **Android: Edit Remembered Values** from the command palette. File names are in the plugin settings.

## Requirements

On first use and after updates, the plugin downloads its program for your system (about 1.5 MB) from its [GitHub releases](https://github.com/loshine/winc-android/releases) and checks it against the checksums included in the plugin. If the download fails, the terminal or a notification shows which file to download yourself and where to put it. If you open a dialog first, the download runs in the background and the list says so. Open Logcat to see why it failed.

It runs on macOS (Apple silicon and Intel), Linux (x86_64 and ARM64) and Windows (x86_64). It needs **adb** (Android SDK Platform-Tools), looked up in the SDK path setting, `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `local.properties`, the default SDK folders, and `PATH`. Starting emulators also needs the Android Emulator, looked up in the same places.

## Settings

* **Android SDK Path**: set this if `adb` is not found.
* **Application ID**: packages matched by `package:mine`, separated by commas. When empty they are the ones reported by Gradle, see below. Until the project has been synced, they are guessed from build outputs and `build.gradle(.kts)`. Instrumented tests that have been built are included.
* **Screenshot file name**, **Recording file name**: can include the date, time and project name, in the same format as Android Studio.

The buffer size, ignored tags and apps, and other Logcat settings are in ⚙ in the Logcat toolbar.

A project opened in Logcat for the first time shows only the logs of its own app (`package:mine`), whose package names are detected.

## Syncing with Gradle

Click **Sync Project with Gradle Files** in the toolbar, or run the command of the same name, to read the app modules, variants and application IDs from the project's own Gradle. This needs Android Gradle plugin 7.0 or later and does not change your project. The variants are kept until you sync again; the application IDs for Logcat only until the build scripts change. When the package names cannot be guessed, **Sync now** in Logcat does the same.

## Differences from Android Studio

Winc plugins cannot draw their own panels, so Logcat is a full-screen terminal program: dialogs are made of characters, and the font is the terminal's. Level and tag colors come from your Winc theme, so they differ from Android Studio's defaults. Also:

* No split panels. Use Winc's terminal splits.
* The screenshot and recording buttons are in Winc's status bar instead of in Logcat.
* The recording time is shown in the terminal instead of in a dialog with a stop button, because Winc dialogs cannot update their contents.
* Winc dialogs cannot show images, so screenshots have no preview window. Rotate or annotate them in the image app that opens them. They cannot be framed or clipped to the display shape.
* No stack trace retracing with ProGuard/R8 mappings.
* No horizontal scroll bar. Use `Shift+wheel`.
* Only the macOS version has been tested on a real system so far.

## Permissions

The plugin asks to run `sh` (macOS, Linux) and `powershell` (Windows). They run the script that downloads and starts the plugin's program. The program itself starts:

* `adb` to list devices and read logs and processes. It clears logs, takes screenshots, records the screen, or installs, starts, stops, kills, crashes, clears or uninstalls an app, only when you choose that action. Recording changes the device's "Show taps" setting to match your choice and restores it afterwards. The recording is stored on the device until it has been copied to your computer.
* `emulator` from the Android SDK, only when you choose an emulator to start. Its output is saved in the plugin's data folder, to show why it failed to start.
* The project's `gradlew`, or `gradle` if there is none, when you run or build an app, clean or sync the project. If the variants have not been read yet, opening the list when adding a run configuration or selecting a variant also runs it once. Like in Android Studio, this runs the build scripts of the project. On macOS and Linux it gets the environment of your login shell, started once in the project folder, so it uses the same Java as in a terminal, also with tools such as mise. If there is no Java, the one in Android Studio is used.
* `winc` to open source files and exported logs.
* The system's open command to open links from the log in your browser, and to open screenshots and recordings or show them in their folder.
* The system's clipboard command to copy screenshots: `osascript` on macOS, `powershell` on Windows, and `wl-copy` or `xclip` on Linux, which you need to install.
* The system's script command to explain why a recording could not be saved after its terminal was closed: `osascript` on macOS, `powershell` on Windows and `notify-send` on Linux.

## License

Copyright 2026 Long Shuai (loshine). Licensed under the [Apache License 2.0](LICENSE). Parts are ported from Android Studio and the IntelliJ Platform, see [LICENSE-THIRD-PARTY.md](LICENSE-THIRD-PARTY.md).
