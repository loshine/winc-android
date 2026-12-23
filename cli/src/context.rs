//! 各个子命令共用的运行环境：adb、项目与命令行选项。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::adb::{self, Adb};
use crate::emulator::Emulator;
use crate::util::absolute;

pub struct Context {
    /// 找不到时为 `None`。
    pub adb: Option<Adb>,
    /// 没有安装时为 `None`。
    pub emulator: Option<Emulator>,
    /// 项目的根目录。
    pub root: PathBuf,
    options: HashMap<String, String>,
}

impl Context {
    /// `args` 是子命令之后的参数。
    pub fn new(args: impl Iterator<Item = String>) -> Self {
        let options = options(args);
        let root = absolute(Path::new(options.get("--project").map_or("", String::as_str)));
        let sdk = options.get("--sdk").map(String::as_str).filter(|sdk| !sdk.trim().is_empty());
        Self { adb: Adb::find(sdk, &root), emulator: Emulator::find(sdk, &root), root, options }
    }

    /// 选项的值，没有设置时为空。
    pub fn option(&self, name: &str) -> &str {
        self.options.get(name).map_or("", |value| value.trim())
    }

    /// 用户在设置中填写的 SDK 位置。
    pub fn sdk(&self) -> Option<&str> {
        Some(self.option("--sdk")).filter(|sdk| !sdk.is_empty())
    }

    pub fn adb(&self) -> Result<&Adb, String> {
        self.adb.as_ref().ok_or_else(|| adb::NOT_FOUND.to_owned())
    }
}

/// 写作 `--名称 值` 或 `--名称=值`。前一种的值为空时可能整个缺失，后面紧跟着下一个选项，因此可能以 `--` 开头的值须用后一种。
fn options(args: impl Iterator<Item = String>) -> HashMap<String, String> {
    let mut options = HashMap::new();
    let mut args = args.peekable();
    while let Some(name) = args.next() {
        if !name.starts_with("--") {
            continue;
        }
        if let Some((name, value)) = name.split_once('=') {
            options.insert(name.to_owned(), value.to_owned());
        } else if let Some(value) = args.next_if(|next| !next.starts_with("--")) {
            options.insert(name, value);
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::options;

    #[test]
    fn reads_joined_values() {
        let options = options(["--launch-flags=--es a 'b=c'", "--launch=", "--sdk", "/s"].map(str::to_owned).into_iter());
        assert_eq!((&*options["--launch-flags"], &*options["--launch"], &*options["--sdk"]), ("--es a 'b=c'", "", "/s"));
    }

    #[test]
    fn skips_options_without_value() {
        let args = ["--project", "/p", "--sdk", "--application-id", "com.a"].map(str::to_owned);
        let options = options(args.into_iter());
        assert_eq!(options.len(), 2);
        assert_eq!(options["--application-id"], "com.a");
    }
}
