//! Winc 从项目文件识别出的常用命令。
//!
//! 只要有了 `.winc/run.json`，Winc 就不再列出它自己识别的命令。新建该文件时把它们一并写入，否则会从运行菜单中消失。
//! 只包括 Android 项目中常见的几种，名称与命令和 Winc 的一致。

use std::fs;
use std::path::Path;

use crate::json;

/// 优先列出的脚本，按常用的顺序。
const COMMON: [&str; 7] = ["dev", "start", "serve", "run", "build", "test", "lint"];
const MAX_SCRIPTS: usize = 6;

/// 依次为名称与命令。
pub fn commands(root: &Path) -> Vec<(String, String)> {
    let found: Vec<_> = [node(root), gradle(root), flutter(root)].into_iter().flatten().collect();
    let label = |(tool, name): &(String, String)| {
        let repeated = found.iter().filter(|(_, other)| other == name).count() > 1;
        // 名称相同时注明工具。
        let short = tool.trim_start_matches("./").trim_end_matches(" run");
        if repeated { format!("{name} ({short})") } else { name.clone() }
    };
    found.iter().map(|command| (label(command), format!("{} {}", command.0, command.1))).collect()
}

/// 每条命令由工具与名称组成。
fn command(tool: &str, name: &str) -> (String, String) {
    (tool.to_owned(), name.to_owned())
}

/// `package.json` 中的脚本，如 React Native 项目的。
fn node(root: &Path) -> Vec<(String, String)> {
    let Some(package) = fs::read_to_string(root.join("package.json")).ok().and_then(|text| json::parse(&text).ok()) else {
        return Vec::new();
    };
    let json::Value::Object(scripts) = package.get("scripts") else { return Vec::new() };
    let locks = [("pnpm-lock.yaml", "pnpm run"), ("yarn.lock", "yarn run"), ("bun.lock", "bun run"), ("bun.lockb", "bun run")];
    let tool = locks.iter().find(|(lock, _)| root.join(lock).exists()).map_or("npm run", |(_, tool)| tool);
    // 名称会写进命令行，跳过含有特殊字符的。
    let is_plain = |name: &&str| {
        !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-:.+/@".contains(c))
    };
    let mut names: Vec<_> = scripts.iter().map(|(name, _)| name.as_str()).filter(is_plain).collect();
    names.sort_by_key(|name| COMMON.iter().position(|common| common == name).unwrap_or(COMMON.len()));
    names.into_iter().take(MAX_SCRIPTS).map(|name| command(tool, name)).collect()
}

fn gradle(root: &Path) -> Vec<(String, String)> {
    if !["build.gradle", "build.gradle.kts"].iter().any(|name| root.join(name).is_file()) {
        return Vec::new();
    }
    let tool = if root.join("gradlew").exists() { "./gradlew" } else { "gradle" };
    let test = root.join("src/test").is_dir().then(|| command(tool, "test"));
    std::iter::once(command(tool, "build")).chain(test).collect()
}

fn flutter(root: &Path) -> Vec<(String, String)> {
    let pubspec = fs::read_to_string(root.join("pubspec.yaml")).unwrap_or_default();
    if !pubspec.lines().any(|line| line.trim_start().starts_with("flutter:")) {
        return Vec::new();
    }
    let run = root.join("lib/main.dart").is_file().then(|| command("flutter", "run"));
    let test = root.join("test").is_dir().then(|| command("flutter", "test"));
    run.into_iter().chain(test).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_commands() {
        let root = std::env::temp_dir().join(format!("winc-detected-{}", std::process::id()));
        fs::create_dir_all(root.join("test")).unwrap();
        fs::create_dir_all(root.join("lib")).unwrap();
        assert!(commands(&root).is_empty());
        let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        write("package.json", r#"{"scripts": {"android": "x", "build": "x", "a; b": "x", "start": "x"}}"#);
        write("yarn.lock", "");
        write("build.gradle", "");
        write("gradlew", "");
        write("pubspec.yaml", "dependencies:\n  flutter:\n    sdk: flutter\n");
        write("lib/main.dart", "");
        let expected = [
            ("start", "yarn run start"),
            ("build (yarn)", "yarn run build"),
            ("android", "yarn run android"),
            ("build (gradlew)", "./gradlew build"),
            ("run", "flutter run"),
            ("test", "flutter test"),
        ];
        assert_eq!(commands(&root), expected.map(|(name, command)| (name.to_owned(), command.to_owned())));
        fs::remove_dir_all(&root).unwrap();
    }
}
