//! 调用 Winc 与系统浏览器。

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::adb::{find_program, path_folders};
use crate::util::spawn;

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
    if cfg!(target_os = "macos") {
        run("open", &[url])
    } else if cfg!(windows) {
        run("rundll32", &["url.dll,FileProtocolHandler", url])
    } else {
        run("xdg-open", &[url])
    }
}

fn run(program: impl AsRef<OsStr>, args: &[impl AsRef<OsStr>]) -> io::Result<()> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // 回收结束的进程。
    spawn("launcher", move || drop(child.wait()));
    Ok(())
}
