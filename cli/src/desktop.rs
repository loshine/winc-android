//! 调用 Winc、系统浏览器、文件管理器、剪贴板与对话框。

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::adb::find_program;
use crate::sdk::path_folders;
use crate::util::{config_home, env, home, regex, spawn};

/// 在 Winc 中打开文件，`line` 为 0 时不指定行。
pub fn open_file(file: &Path, line: u32) -> io::Result<()> {
    let mut target = file.as_os_str().to_owned();
    if line > 0 {
        target.push(format!(":{line}"));
    }
    let known = ["/opt/homebrew/bin", "/usr/local/bin", "/Applications/winc.app/Contents/MacOS"].map(PathBuf::from);
    let program = find_program("winc", path_folders().into_iter().chain(known)).unwrap_or_else(|| PathBuf::from("winc"));
    run(&program, &[&target])
}

/// 只接受 http 与 https 网址：日志内容不受信任，其他协议可能启动任意程序。
pub fn browse(url: &str) -> io::Result<()> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(io::Error::other(format!("Unsupported URL: {url}")));
    }
    open(url.as_ref())
}

/// 用系统默认的程序打开文件。
pub fn open_with_default(file: &Path) -> io::Result<()> {
    open(file.as_os_str())
}

fn open(target: &OsStr) -> io::Result<()> {
    if cfg!(target_os = "macos") {
        run("open", &[target])
    } else if cfg!(windows) {
        run("rundll32", &["url.dll,FileProtocolHandler".as_ref(), target])
    } else {
        run("xdg-open", &[target])
    }
}

/// 在文件管理器中显示文件。Linux 没有通用的选中方式，只打开所在目录。
pub fn show_in_folder(file: &Path) -> io::Result<()> {
    if cfg!(target_os = "macos") {
        return run("open", &["-R".as_ref(), file.as_os_str()]);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 引号只能包住路径，不能包住整个参数。
        let mut command = Command::new("explorer");
        command.raw_arg(format!("/select,\"{}\"", file.display()));
        return launch(command);
    }
    #[cfg(not(windows))]
    open(file.parent().unwrap_or(file).as_os_str())
}

/// 把 PNG 图片放入剪贴板。
pub fn copy_image(png: &[u8]) -> io::Result<()> {
    // 系统的命令只能从文件读取。
    let file = std::env::temp_dir().join(format!("winc-android-{}.png", std::process::id()));
    let copied = fs::write(&file, png).and_then(|()| copy_image_file(&file));
    if let Err(e) = fs::remove_file(&file) {
        crate::log::warn(format_args!("Failed to delete {}", file.display()), e);
    }
    copied
}

fn copy_image_file(png: &Path) -> io::Result<()> {
    let mut command;
    if cfg!(target_os = "macos") {
        command = Command::new("osascript");
        let copy = "set the clipboard to (read (POSIX file (item 1 of argv)) as «class PNGf»)";
        command.args(["-e", "on run argv", "-e", copy, "-e", "end run"]).arg(png);
    } else if cfg!(windows) {
        command = Command::new("powershell");
        let copy = "$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
                    $image = [Drawing.Image]::FromFile($env:WINC_ANDROID_IMAGE); \
                    [Windows.Forms.Clipboard]::SetImage($image); $image.Dispose()";
        command.args(["-NoProfile", "-STA", "-Command", copy]).env("WINC_ANDROID_IMAGE", png);
    } else if env("WAYLAND_DISPLAY").is_some() {
        command = Command::new("wl-copy");
        command.args(["--type", "image/png"]).stdin(fs::File::open(png)?);
    } else {
        command = Command::new("xclip");
        command.args(["-selection", "clipboard", "-t", "image/png", "-i"]).arg(png);
    }
    // xclip 会留在后台提供内容，不能等待它的输出。
    let status = command.stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other(format!("{:?} exited with {status}", command.get_program()))) }
}

/// 弹出系统对话框说明错误，不等待用户关闭。
pub fn alert(message: &str) -> io::Result<()> {
    if cfg!(target_os = "macos") {
        let show = "display alert \"Android\" message (item 1 of argv) as critical";
        run("osascript", &["-e", "on run argv", "-e", show, "-e", "end run", message])
    } else if cfg!(windows) {
        let show = "Add-Type -AssemblyName System.Windows.Forms; \
                    [void] [Windows.Forms.MessageBox]::Show($env:WINC_ANDROID_MESSAGE, 'Android', 'OK', 'Error')";
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-Command", show]).env("WINC_ANDROID_MESSAGE", message);
        launch(command)
    } else {
        run("notify-send", &["--urgency=critical", "Android", message])
    }
}

pub fn desktop_folder() -> PathBuf {
    let home = home();
    if cfg!(windows) {
        // OneDrive 备份桌面时，桌面在它的目录中。
        let synced = env("OneDrive").map(|folder| Path::new(&folder).join("Desktop"));
        return synced.filter(|folder| folder.is_dir()).unwrap_or_else(|| home.join("Desktop"));
    }
    let configured = if cfg!(target_os = "linux") { xdg_desktop(&home) } else { None };
    configured.unwrap_or_else(|| home.join("Desktop"))
}

fn xdg_desktop(home: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(config_home().join("user-dirs.dirs")).ok()?;
    let found = regex!(r#"(?m)^XDG_DESKTOP_DIR="(?:\$HOME(/[^"]*)?|(/[^"]*))"$"#).captures(&text)?;
    Some(match found.get(2) {
        Some(absolute) => PathBuf::from(absolute.as_str()),
        None => home.join(found.get(1).map_or("", |rest| rest.as_str().trim_start_matches('/'))),
    })
}

fn run(program: impl AsRef<OsStr>, args: &[impl AsRef<OsStr>]) -> io::Result<()> {
    let mut command = Command::new(program);
    command.args(args);
    launch(command)
}

/// 启动程序，不等待它结束。
fn launch(mut command: Command) -> io::Result<()> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // 截图或录屏保存后随即退出，打开的程序不能随本进程组一起结束。
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    // 回收结束的进程。
    spawn("launcher", move || drop(child.wait()));
    Ok(())
}
