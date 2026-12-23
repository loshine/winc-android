//! 诊断日志。界面占用终端，错误不能写到标准错误，设置环境变量 `WINC_ANDROID_LOG` 后写入该文件。

use std::fmt::Display;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::{LazyLock, Mutex};

static FILE: LazyLock<Option<Mutex<String>>> = LazyLock::new(|| crate::util::env("WINC_ANDROID_LOG").map(Mutex::new));

pub fn warn(message: impl Display, error: impl Display) {
    let Some(file) = &*FILE else { return };
    let path = file.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(mut out) = OpenOptions::new().create(true).append(true).open(&*path) {
        // 诊断日志本身写不了时没有别的去处。
        let _ = writeln!(out, "{} {message}: {error}", chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.6f"));
    }
}
