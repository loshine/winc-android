# Android

在 [Winc](https://github.com/DEEIX-AI/Winc) 中使用与 Android Studio 一致的 Logcat：相同的过滤语法、格式、图标与操作，配色跟随 Winc 主题。

插件按功能逐个开发，目前只提供 Logcat。

## 打开

点击工具栏的 **Logcat** 按钮、在项目右键菜单中选择，或运行命令「Android：打开 Logcat」。Logcat 会在一个终端标签中打开；需要同时查看多份日志时，再打开一次即可。

## 过滤

| 写法 | 含义 |
| --- | --- |
| `package:mine` | 当前项目的应用 |
| `tag:` `package:` `process:` `message:` `line:` | 字段包含文字 |
| `tag=:` | 完全相同 |
| `tag~:` | 匹配正则表达式 |
| `-tag:` | 取反，可与 `=`、`~` 组合 |
| `level:WARN` | 不低于该级别 |
| `is:crash` `is:stacktrace` `is:firebase` `is:error` | 崩溃、堆栈、Firebase、恰为该级别 |
| `age:5m` | 最近一段时间，单位为 `s` `m` `h` `d` |
| `name:Foo` | 为过滤条件命名，显示在历史中 |
| `&` `\|` `( )` | 组合条件 |

不写运算符时，同一字段的条件之间为「或」，不同字段之间为「与」。语法有误时，整段文字按普通文字匹配。

## 快捷键

| 按键 | 操作 |
| --- | --- |
| `Tab` / `Esc` | 切换到过滤框 / 回到日志 |
| `Ctrl+Space` | 补全 |
| `Ctrl+F`、`F3`、`Shift+F3` | 查找、下一个、上一个 |
| `Ctrl+L` | 清除 |
| `Ctrl+P` | 暂停或继续 |
| `Ctrl+R` | 重启 Logcat；查看文件时重新载入 |
| `Ctrl+G` | 滚动到末尾 |
| `Ctrl+T` | 自动换行 |
| `Ctrl+Y` | 切换标准与紧凑视图 |
| `Ctrl+O` | 格式菜单 |
| `Ctrl+S` | 导出 |
| `Ctrl+C` | 复制选中的文字；没有选中时连按两次退出 |
| `Ctrl+单击` 或 `Alt+单击` | 将标签、包名等加入或移出过滤条件 |
| `Shift+滚轮` | 左右滚动 |

其余操作在左侧工具栏和右键菜单中。

> 日志区由 Logcat 处理鼠标，请用 `Ctrl+C` 复制其中选中的文字。`⌘C` 只复制 Winc 终端自己的选区，按住 `Shift` 拖动可以建立这种选区。

## 依赖

首次使用和更新后，插件会从 [GitHub 发布页](https://github.com/loshine/winc-android/releases)下载适合本机的 Logcat 程序（约 1.5 MB），并用插件自带的校验值核对。下载失败时，终端会显示需要自行下载的文件和存放位置。

支持 macOS（Apple 芯片与 Intel）、Linux（x86_64 与 ARM64）和 Windows（x86_64）。需要本机已有 **adb**（Android SDK Platform-Tools）：依次查找插件设置中的 SDK 路径、`ANDROID_HOME`、`ANDROID_SDK_ROOT`、`local.properties`、系统默认目录和 `PATH`。

## 设置

* **Android SDK 路径**：自动查找不到 `adb` 时填写。
* **应用包名**：`package:mine` 对应的包名，多个用逗号分隔。留空时从构建产物和 `build.gradle(.kts)` 识别。

缓冲区大小、忽略的标签与应用等选项在 Logcat 左侧的 ⚙ 中。

项目首次打开 Logcat 时，自动检测包名，只显示本项目应用的日志（即 `package:mine`）。

## 与 Android Studio 的差别

Winc 的插件不能绘制自己的面板，因此 Logcat 是终端里的全屏程序，对话框以字符呈现，字体随终端设置。日志级别与标签的颜色取自 Winc 主题，因此与 Android Studio 的默认配色不同。此外：

* 没有拆分面板，请使用 Winc 的终端分屏。
* 没有截图与录屏按钮。
* 不支持用 ProGuard/R8 映射还原堆栈。
* 没有横向滚动条，请用 `Shift+滚轮`。
* 目前只有 macOS 版在真实环境中验证过。

## 权限说明

插件申请运行 `sh`（macOS、Linux）与 `powershell`（Windows），用来执行下载并启动 Logcat 的脚本。Logcat 本身会启动：

* `adb`：列出设备、读取日志与进程。选择相应操作时才会清除日志，或停止、结束、崩溃应用。
* `winc`：打开源码与导出的文件。
* 系统的打开命令：在浏览器中打开日志里的网址。

## 许可证

Copyright 2026 Long Shuai (loshine)。以 [Apache License 2.0](LICENSE) 许可发布。部分内容移植自 Android Studio 与 IntelliJ Platform，见 [LICENSE-THIRD-PARTY.md](LICENSE-THIRD-PARTY.md)。
