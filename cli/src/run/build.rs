//! 只构建、清理与重新构建，不需要连接设备。在终端中运行，直接显示进度。

use crate::context::Context;
use crate::gradle;

use super::saved::Saved;
use super::{apk, choose_variant, say};

/// 子命令 `build`：构建“运行”所用的变体。
pub fn build(context: &Context) -> Result<String, String> {
    build_variant(context, false)
}

/// 子命令 `rebuild`：清理后再构建。
pub fn rebuild(context: &Context) -> Result<String, String> {
    build_variant(context, true)
}

/// 子命令 `clean`：删除所有模块的构建结果。
pub fn clean(context: &Context) -> Result<String, String> {
    let gradle = gradle::find(context)?;
    say("Cleaning the project");
    gradle.clean()?;
    Ok(String::from("\nCleaned the project\n"))
}

fn build_variant(context: &Context, clean: bool) -> Result<String, String> {
    let gradle = gradle::find(context)?;
    let variant = choose_variant(&gradle, &Saved::load(&gradle).variant)?;
    say(&format!("{} {variant}", if clean { "Rebuilding" } else { "Building" }));
    let folder = gradle.build(&variant, clean)?.folder;
    let files: String = apk::files(&folder)?.iter().map(|file| format!("  {}\n", file.display())).collect();
    Ok(format!("\nBuilt {variant}\n{files}"))
}
