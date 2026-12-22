# Android

面向 [Winc](https://github.com/DEEIX-AI/Winc) 的声明式 Android 开发插件，集成 Gradle 构建运行、ADB 设备调试与 Android 模拟器（AVD）管理。

## 功能概览

### Gradle 构建与运行
* **构建、安装并启动**：执行 `:<module>:install<Variant>`（自动通过 `ANDROID_SERIAL` 绑定选定设备），安装完成后自动拉起应用主界面。
* **构建 / 安装 / 清理**：支持 `assemble<Variant>`、`install<Variant>`、`clean` 以及自定义 Gradle 任务。
* **测试与 Lint**：支持单元测试（`test<Variant>UnitTest`）、仪器测试（`connected<Variant>AndroidTest`）和 Android Lint（`lint<Variant>`）。
* **错误跳转**：内置 Kotlin、Java 与 Android XML/AAPT2 错误匹配规则，可直接点击报错跳转源码行。

### ADB 设备与调试
* **动态设备发现**：在设置和「Android 控制台」中自动执行 `adb devices -l` 发现已连接的真机与模拟器并展示型号。
* **实时 Logcat**：一键在内置终端打开彩色 Logcat（应用正在运行时自动按 PID 过滤，也可按最低日志级别或自定义 Tag 过滤）。
* **APK 安装**：支持通过文件选择器安装 `.apk`，或在文件树右键 `.apk` 文件直接安装。
* **常用设备操作**：启动应用、强行停止、清除应用数据、卸载应用、截取屏幕 PNG、查看当前前台 Activity。

### 模拟器（AVD）管理
* **动态发现 AVD**：自动通过 `emulator -list-avds` 列出本机所有虚拟设备。
* **启动 / 冷启动 / 关闭**：支持正常启动、无快照冷启动（`-no-snapshot-load`），以及通过 `adb emu kill` 关闭目标模拟器。

### Android 控制台
* 点击工具栏或状态栏的 **Android** 按钮打开控制台对话框，集中切换 Gradle 模块、构建变体、目标设备、应用包名和 Logcat 级别，并直接执行常用操作。

## 依赖工具

本插件仅调用本机已安装的 Android 工具链，不会自动下载或安装任何二进制程序。

| 工具 | 用途 |
| --- | --- |
| JDK 与 Gradle / `./gradlew` | 构建、测试与 Lint 检查 |
| Android SDK Platform-Tools（`adb`） | 设备发现、安装 APK、Logcat、截屏与应用控制 |
| Android Emulator（`emulator`） | 列出并启动 AVD 模拟器（仅使用真机时可选） |

### 安装方式

* **macOS**：安装 [Android Studio](https://developer.android.com/studio)，或通过 Homebrew 安装 platform-tools：
  ```sh
  brew install --cask android-platform-tools
  ```
* **Linux**：安装 [Android Studio](https://developer.android.com/studio) 或通过包管理器安装（如 `sudo apt install android-sdk-platform-tools`）。
* **Windows**：安装 [Android Studio](https://developer.android.com/studio) 或通过 winget 安装：
  ```powershell
  winget install Google.PlatformTools
  ```

### SDK 路径自动探测顺序

即使 `adb` 或 `emulator` 未加入全局 `PATH`，插件也会依次尝试查找：
1. 插件设置中的「Android SDK 路径」（`sdkPath`）
2. 环境变量 `ANDROID_HOME`、`ANDROID_SDK_ROOT`
3. 项目根目录 `local.properties` 中的 `sdk.dir`
4. 系统默认 SDK 目录（macOS `~/Library/Android/sdk`、Linux `~/Android/Sdk`、Windows `%LOCALAPPDATA%\Android\Sdk`）
5. 系统 `PATH`

## 权限说明

插件申请运行 `sh`、`powershell`、`adb`、`emulator`、`gradle`、`gradle.bat`、`gradlew` 和 `gradlew.bat` 的进程权限，首次启用时由你在 Winc 中逐项审批。

## 许可证

MIT — 详见 [LICENSE](LICENSE)。
