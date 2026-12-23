# Android

在 [Winc](https://github.com/DEEIX-AI/Winc) 中使用与 Android Studio 一致的 Logcat：相同的过滤语法、格式、图标与操作，配色跟随 Winc 主题。

插件按功能逐个开发，目前提供运行应用、Logcat、截图与录屏。

## 运行应用

点击工具栏的 **运行** 按钮，或运行命令「Android：运行应用」。插件用项目自己的 Gradle 构建应用，然后安装并启动，进度显示在终端标签中。

点击旁边的 **选择设备与变体** 按钮，选择运行什么、运行到哪里。所选模拟器没有运行时会先启动它。选择按项目记住，之后点击 **运行** 会直接使用。选「自动」时，使用唯一已连接的设备，没有连接设备时使用唯一的模拟器；变体为第一个应用模块的默认变体，优先 `:app`。

首次读取变体可能需要一分钟。如果列表仍为空，稍后再打开一次。

安装时保留应用数据。已安装的应用签名不同或版本更高时，会先询问再卸载。暂不安装动态功能模块（dynamic feature）。

## 打开 Logcat

点击工具栏的 **Logcat** 按钮、在项目右键菜单中选择，或运行命令「Android：打开 Logcat」。Logcat 会在一个终端标签中打开；需要同时查看多份日志时，再打开一次即可。

顶部的设备菜单先列出已连接的设备，再列出已创建的模拟器。选择未运行的模拟器会启动它，连接后自动显示日志；关闭 Logcat 后模拟器继续运行。所选的设备按项目记住。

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

## 截图与录屏

点击工具栏中 Logcat 旁边的 **截图** 或 **录屏** 按钮，或运行命令「Android：截图」「Android：录屏」。在弹出的对话框中选择选项，单击 **运行**，不需要先打开 Logcat。只连接一台设备时，设备保持「自动」即可。

* **截图**：保存为 PNG，默认用系统的图片程序打开。也可以只保存，或复制到剪贴板而不保存。
* **录屏**：录制时终端里实时显示时长，在终端中按 `Enter` 或 `Ctrl+C` 即停止并保存。关闭终端标签页、退出 Winc 或再次开始录屏，效果相同。Android 14 及以上最长 30 分钟，更早的系统 3 分钟。模拟器默认用自带的录屏功能，最长 30 分钟，保存为 WebM；其他情况为 MP4。

文件默认存到桌面。勾选 **为此项目记住这些值** 后，下次单击按钮会直接截图或录屏，不再询问；要更改时，在命令面板中运行「Android：编辑记住的值」。文件名在插件设置中更改。

## 依赖

首次使用和更新后，插件会从 [GitHub 发布页](https://github.com/loshine/winc-android/releases)下载适合本机的程序（约 1.5 MB），并用插件自带的校验值核对。下载失败时，终端或通知会显示需要自行下载的文件和存放位置。

支持 macOS（Apple 芯片与 Intel）、Linux（x86_64 与 ARM64）和 Windows（x86_64）。需要本机已有 **adb**（Android SDK Platform-Tools）：依次查找插件设置中的 SDK 路径、`ANDROID_HOME`、`ANDROID_SDK_ROOT`、`local.properties`、系统默认目录和 `PATH`。启动模拟器还需要 Android Emulator，查找位置相同。

## 设置

* **Android SDK 路径**：自动查找不到 `adb` 时填写。
* **应用包名**：`package:mine` 对应的包名，多个用逗号分隔。留空时使用 Gradle 报告的包名，见下文；还没有同步时，从构建产物和 `build.gradle(.kts)` 推测。
* **截图文件名**、**录屏文件名**：可包含日期、时间与项目名，写法同 Android Studio。

缓冲区大小、忽略的标签与应用等选项在 Logcat 左侧的 ⚙ 中。

项目首次打开 Logcat 时，自动检测包名，只显示本项目应用的日志（即 `package:mine`）。

## 同步 Gradle 项目

运行命令「Android：同步 Gradle 项目」，由项目自己的 Gradle 报告应用模块、变体与包名。需要 Android Gradle 插件 7.0 或更高版本，不会改动项目。结果会保留到构建脚本变化为止。推测不出包名时，点击 Logcat 中的 **Sync now** 效果相同。

## 与 Android Studio 的差别

Winc 的插件不能绘制自己的面板，因此 Logcat 是终端里的全屏程序，对话框以字符呈现，字体随终端设置。日志级别与标签的颜色取自 Winc 主题，因此与 Android Studio 的默认配色不同。此外：

* 没有拆分面板，请使用 Winc 的终端分屏。
* 截图与录屏的按钮在 Winc 的工具栏中，不在 Logcat 里。
* 录屏时长显示在终端里，而不是带停止按钮的对话框中，因为 Winc 的对话框不能更新内容。
* Winc 的对话框不能显示图片，因此截图没有预览窗口，旋转、标注等请在打开它的图片程序中进行。也不能加设备外框或按屏幕形状裁剪。
* 不支持用 ProGuard/R8 映射还原堆栈。
* 没有横向滚动条，请用 `Shift+滚轮`。
* 目前只有 macOS 版在真实环境中验证过。

## 权限说明

插件申请运行 `sh`（macOS、Linux）与 `powershell`（Windows），用来执行下载并启动插件程序的脚本。程序本身会启动：

* `adb`：列出设备、读取日志与进程。选择相应操作时才会清除日志、截图、录屏，或停止、结束、崩溃应用。录屏时会按所选项临时更改设备的“显示点按操作反馈”设置，结束后恢复；录像先存放在设备上，取回后删除。
* Android SDK 中的 `emulator`：只在选择启动模拟器时运行。输出保存在插件的数据目录中，用来说明启动失败的原因。
* 项目的 `gradlew`，没有时为 `gradle`：只在运行应用或同步项目时运行。与 Android Studio 一样，这会执行项目的构建脚本。找不到 Java 时使用 Android Studio 自带的。
* `winc`：打开源码与导出的文件。
* 系统的打开命令：在浏览器中打开日志里的网址，打开或在文件夹中显示截图与录像。
* 系统的剪贴板命令：复制截图。macOS 为 `osascript`，Windows 为 `powershell`，Linux 为 `wl-copy` 或 `xclip`，需要自行安装。
* 系统的脚本命令：终端已关闭而录像保存失败时说明原因。macOS 为 `osascript`，Windows 为 `powershell`，Linux 为 `notify-send`。

## 许可证

Copyright 2026 Long Shuai (loshine)。以 [Apache License 2.0](LICENSE) 许可发布。部分内容移植自 Android Studio 与 IntelliJ Platform，见 [LICENSE-THIRD-PARTY.md](LICENSE-THIRD-PARTY.md)。
