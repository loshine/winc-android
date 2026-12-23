//! Android SDK 可能的位置。

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::util::{env, home, regex};

/// 依次为设置、环境变量、`local.properties` 与默认目录，不检查是否存在。
pub fn folders(configured: Option<&str>, project: &Path) -> Vec<PathBuf> {
    let home = home();
    let configured = configured.map(|sdk| sdk.strip_prefix("~/").map_or_else(|| PathBuf::from(sdk), |rest| home.join(rest)));
    let folders = [
        configured,
        env("ANDROID_HOME").map(PathBuf::from),
        env("ANDROID_SDK_ROOT").map(PathBuf::from),
        in_properties(&project.join("local.properties")).map(PathBuf::from),
        Some(home.join("Library/Android/sdk")),
        Some(home.join("Android/Sdk")),
        env("LOCALAPPDATA").map(|folder| Path::new(&folder).join("Android/Sdk")),
    ];
    folders.into_iter().flatten().filter(|folder| !folder.as_os_str().is_empty()).collect()
}

/// `PATH` 中的目录。
pub fn path_folders() -> Vec<PathBuf> {
    std::env::var_os("PATH").map(|path| split_path(&path)).unwrap_or_default()
}

/// 拆分 `PATH` 的值，忽略其中的空项。
pub fn split_path(path: &OsStr) -> Vec<PathBuf> {
    std::env::split_paths(path).filter(|folder| !folder.as_os_str().is_empty()).collect()
}

/// `local.properties` 中的 `sdk.dir`，其中的冒号与反斜杠是转义过的。
fn in_properties(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    let value = regex!(r"(?m)^[ \t\f]*sdk\.dir[ \t\f]*[=:][ \t\f]*(.+?)\r?$").captures_iter(&text).last()?;
    Some(regex!(r"\\(.)").replace_all(&value[1], "$1").into_owned())
}
