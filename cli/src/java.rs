//! 查找运行 Gradle 所需的 Java。

use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::adb::find_program;
use crate::shell::Environment;
use crate::util::{env, home};

/// 需要为 Gradle 设置的 `JAVA_HOME`，即 Android Studio 自带的 Java。环境中已有可用的 Java，或者找不到时为 `None`。
pub fn home_for_gradle(environment: &Environment) -> Option<PathBuf> {
    let is_home = |folder: &PathBuf| find_program("java", [folder.join("bin")]).is_some();
    if environment.get("JAVA_HOME").map(PathBuf::from).is_some_and(|folder| is_home(&folder)) || on_path(environment) {
        return None;
    }
    studio_folders().into_iter().find(is_home)
}

fn on_path(environment: &Environment) -> bool {
    let Some(java) = find_program("java", environment.path_folders()) else { return false };
    if !cfg!(target_os = "macos") || !java.starts_with("/usr/bin") {
        return true;
    }
    // macOS 总有这个程序，没有安装 Java 时它只会提示安装。
    let quiet = Command::new("/usr/libexec/java_home").stdout(Stdio::null()).stderr(Stdio::null()).status();
    quiet.is_ok_and(|status| status.success())
}

/// 各系统中 Android Studio 自带的 Java，不检查是否存在。
fn studio_folders() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        let folders = [PathBuf::from("/Applications"), home().join("Applications")];
        let mut apps: Vec<_> = folders.iter().filter_map(|folder| std::fs::read_dir(folder).ok()).flatten().flatten().collect();
        apps.retain(|app| app.file_name().to_string_lossy().starts_with("Android Studio"));
        // 正式版的名称最短，优先使用。
        apps.sort_by_key(|app| app.file_name().len());
        return apps.into_iter().map(|app| app.path().join("Contents/jbr/Contents/Home")).collect();
    }
    if cfg!(windows) {
        let programs = env("ProgramFiles").map(|folder| PathBuf::from(folder).join("Android/Android Studio/jbr"));
        let local = env("LOCALAPPDATA").map(|folder| PathBuf::from(folder).join("Programs/Android Studio/jbr"));
        return programs.into_iter().chain(local).collect();
    }
    let home = home();
    vec![
        PathBuf::from("/opt/android-studio/jbr"),
        PathBuf::from("/usr/local/android-studio/jbr"),
        home.join("android-studio/jbr"),
        PathBuf::from("/snap/android-studio/current/jbr"),
    ]
}
