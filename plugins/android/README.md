# Android

Declarative Android development plugin for [Winc](https://github.com/DEEIX-AI/Winc) covering Gradle build & run, ADB device debugging, and Android Emulator (AVD) management.

## Features

### Gradle Build & Run
* **Build, Install & Run**: Runs `:<module>:install<Variant>` (respecting the selected ADB device via `ANDROID_SERIAL`) and launches the app's launcher Activity.
* **Assemble / Install / Clean**: Build APKs, install to device, or clean Gradle build outputs.
* **Testing & Lint**: Run JVM unit tests (`test<Variant>UnitTest`), instrumented tests (`connected<Variant>AndroidTest`), Android Lint (`lint<Variant>`), or arbitrary Gradle tasks.
* **Compiler Diagnostics**: Parses Kotlin, Java, and Android XML/AAPT2 error lines so you can jump straight to the offending file and line.

### ADB Device & Debugging
* **Dynamic Device Discovery**: Automatically discovers connected devices and emulators via `adb devices -l` with model labels.
* **Logcat**: Opens live colored Logcat in the terminal (automatically scoped to the app's PID when running, or filtered by priority/tag).
* **APK Installation**: Install any `.apk` via file picker or directly from the right-click context menu on an `.apk` file.
* **App & Device Utilities**: Launch app, force stop, clear app data, uninstall app, capture PNG screenshots, and inspect the currently resumed Activity.

### Emulator (AVD) Management
* **Dynamic AVD Discovery**: Lists all AVDs configured on your machine via `emulator -list-avds`.
* **Start / Cold Boot / Stop**: Launch an AVD normally or with `-no-snapshot-load`, and shut down the active emulator via `adb emu kill`.

### Android Workspace Dialog
* Click **Android** in the toolbar or status bar to switch Gradle module, build variant, target device, application ID, and Logcat level in one place.

## Requirements

This plugin calls the Android toolchain already installed on your machine and never downloads binaries itself.

| Tool | Purpose |
| --- | --- |
| JDK + Gradle / `./gradlew` | Building, testing, and linting Android projects |
| Android SDK Platform-Tools (`adb`) | Device discovery, APK install, Logcat, screenshots, app lifecycle |
| Android Emulator (`emulator`) | Listing and starting AVDs (optional if only using physical devices) |

### Installing the Android Toolchain

* **macOS**: Install [Android Studio](https://developer.android.com/studio), or via Homebrew:
  ```sh
  brew install --cask android-platform-tools
  ```
* **Linux**: Install [Android Studio](https://developer.android.com/studio) or install `adb` from your package manager (e.g. `sudo apt install android-sdk-platform-tools`).
* **Windows**: Install [Android Studio](https://developer.android.com/studio) or via winget:
  ```powershell
  winget install Google.PlatformTools
  ```

### SDK Path Resolution

If `adb` or `emulator` is not on your shell `PATH`, the plugin automatically checks:
1. The **Android SDK Path** plugin setting (`sdkPath`)
2. `ANDROID_HOME` and `ANDROID_SDK_ROOT`
3. `sdk.dir` in the project's `local.properties`
4. Default OS SDK directories (`~/Library/Android/sdk`, `~/Android/Sdk`, `%LOCALAPPDATA%\Android\Sdk`)
5. System `PATH`

## Permissions

This plugin requests process execution permissions for `sh`, `powershell`, `adb`, `emulator`, `gradle`, `gradle.bat`, `gradlew`, and `gradlew.bat`.

## License

MIT — see [LICENSE](LICENSE).
