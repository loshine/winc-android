//! 构建、安装并启动应用。在终端中运行，直接显示进度。

mod apk;
pub mod build;
pub mod configuration;
pub mod control;
mod installer;
mod launch;
mod saved;
pub mod select;
mod target;

use std::io::{IsTerminal, Write};

use crate::context::Context;
use crate::gradle::{self, Gradle, Variant};
use crate::logcat::{self, Launched};

use launch::Launch;
use saved::Saved;
use target::Target;

/// 子命令 `run`，使用由 [`select`] 记住的设备与变体，没有选择时自动决定。选项 `--variant` 指定另外的变体，不记住。
/// 选项 `--install-flags` 见 [`installer::install`]，`--launch` 与 `--launch-flags` 见 [`Launch`]。
/// 选项 `--logcat` 为 `true` 时，应用启动后在同一个终端中打开 Logcat。
pub fn run(context: &Context) -> Result<String, String> {
    let adb = context.adb()?;
    let gradle = gradle::find(context)?;
    let selection = Saved::load(&gradle);

    // 先确定设备，避免构建之后才发现没有连接。模拟器在构建的同时启动。
    let target = Target::prepare(context, adb, &selection.device)?;
    let variant = context.option("--variant");
    let variant = choose_variant(&gradle, if variant.is_empty() { &selection.variant } else { variant })?;
    say(&format!("Building {variant}"));
    let built = gradle.build(&variant, false)?;
    let device = target.wait(adb)?;
    let app = apk::read(&built.folder, &device.abis)?;
    installer::install(adb, &device, &app, context.option("--install-flags"))?;
    let launched = Launched { application_id: app.application_id, device: device.id.clone() };
    Saved::update(&gradle, |saved| saved.last = Some(launched.clone()));
    let started = Launch::of(context)
        .start(adb, &device, &launched.application_id, &built.namespace)
        .map_err(|e| format!("The app was installed but not started. {e}"))?;
    let Some(started) = started else {
        say("The app was installed. It has no launcher activity to start.");
        return Ok(String::new());
    };
    say(&format!("Started {started}"));
    if context.option("--logcat") != "true" {
        return Ok(String::new());
    }
    if logcat::is_opened(context, &device.id) {
        say("Its log is shown in the Logcat that is already open.");
        return Ok(String::new());
    }
    // 不在终端中时不能显示。
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        logcat::open(context, Some(launched))?;
    }
    Ok(String::new())
}

/// 没有选择过时，使用第一个应用模块的默认变体，优先名为 `app` 的模块。
fn choose_variant(gradle: &Gradle, selected: &str) -> Result<String, String> {
    let variants = match gradle.cached() {
        Some(variants) => variants,
        // 是否存在由 Gradle 判断，不必先读取一遍。
        None if !selected.is_empty() => return Ok(selected.to_owned()),
        None => {
            say("Reading the app modules and variants");
            gradle.sync(false, true)?
        }
    };
    pick(&variants, selected)
}

fn pick(variants: &[Variant], selected: &str) -> Result<String, String> {
    if variants.is_empty() {
        return Err(gradle::NO_MODULES.to_owned());
    }
    if !selected.is_empty() {
        let found = variants.iter().map(Variant::id).find(|id| id == selected);
        return found
            .ok_or_else(|| format!("The variant {selected} no longer exists. Use “Android: Select Variant” to choose another one."));
    }
    let mut defaults = variants.iter().filter(|variant| variant.default);
    let app = defaults.clone().find(|variant| variant.module == ":app").or_else(|| defaults.next());
    app.map(Variant::id).ok_or_else(|| gradle::NO_MODULES.to_owned())
}

/// 显示进行到哪一步。终端已关闭时写不出去，没有别的事可做。
fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "\n{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_variants() {
        let variant = |module: &str, name: &str, default| Variant {
            module: module.to_owned(),
            name: name.to_owned(),
            application_id: String::new(),
            default,
        };
        let mut variants = vec![variant(":a", "debug", true), variant(":app", "freeDebug", true), variant(":app", "paidDebug", false)];
        assert_eq!(pick(&variants, "").unwrap(), ":app:freeDebug");
        assert_eq!(pick(&variants, ":app:paidDebug").unwrap(), ":app:paidDebug");
        assert!(pick(&variants, ":app:gone").is_err() && pick(&[], "").is_err());
        variants.truncate(1);
        assert_eq!(pick(&variants, "").unwrap(), ":a:debug");
    }
}
