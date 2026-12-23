//! 截图与录像的保存位置和文件名，文件名的写法同 Android Studio。

use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use chrono::{DateTime, Local};

use crate::desktop::desktop_folder;
use crate::util::{absolute, file_name, home, regex};

/// 在 `time` 保存的文件，可能已经存在。`template` 不含扩展名，其中的 `<yyyy>` 等在这里替换。
pub fn file(folder: &str, template: &str, extension: &str, project: &Path, time: &DateTime<Local>) -> Result<PathBuf, String> {
    let template = normalize(template, extension);
    if let Some(error) = template_error(&template) {
        return Err(format!("{error}. Check the file name in the plugin settings: {template}"));
    }
    let name = regex!(r"<(yyyy|yy|MM|dd|HH|mm|ss|zzz|project)>").replace_all(&template, |found: &regex::Captures| {
        let part = match &found[1] {
            "yyyy" => "%Y",
            "yy" => "%y",
            "MM" => "%m",
            "dd" => "%d",
            "HH" => "%H",
            "mm" => "%M",
            "ss" => "%S",
            "zzz" => "%3f",
            _ => return file_name(project),
        };
        time.format(part).to_string()
    });
    Ok(absolute(&resolve(folder).join(format!("{name}.{extension}"))))
}

/// 留空时为桌面，相对路径从用户目录算起。
fn resolve(folder: &str) -> PathBuf {
    let folder = folder.trim().trim_end_matches(['/', MAIN_SEPARATOR]);
    // 桌面不一定在用户目录中，也不一定叫这个名称。
    if folder.is_empty() || folder == "~/Desktop" {
        return desktop_folder();
    }
    let folder = folder.strip_prefix('~').map_or(folder, |rest| rest.trim_start_matches(['/', MAIN_SEPARATOR]));
    home().join(folder)
}

/// 去掉首尾空格与多余的扩展名。
fn normalize(text: &str, extension: &str) -> String {
    let text = text.trim().replace(MAIN_SEPARATOR, "/");
    match text.rsplit_once('.') {
        Some((name, end)) if end.eq_ignore_ascii_case(extension) => name.to_owned(),
        _ => text,
    }
}

/// 文件名无效的原因。
fn template_error(template: &str) -> Option<&'static str> {
    if template.is_empty() {
        Some("No filename provided")
    } else if template.starts_with('/') {
        Some("Filename cannot start with directory separator")
    } else if template.ends_with('/') {
        Some("Filename cannot end with directory separator")
    } else if template.contains("..") || template.contains([':', '\0']) {
        Some("Invalid filename")
    } else {
        None
    }
}

/// 文件已存在时在名称后加上编号。
pub fn unused(file: PathBuf) -> PathBuf {
    if !file.exists() {
        return file;
    }
    let part = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, extension) = (part(file.file_stem()), part(file.extension()));
    (1..).map(|i| file.with_file_name(format!("{stem} ({i}).{extension}"))).find(|file| !file.exists()).unwrap_or(file)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn expands_names() {
        let time = Local.with_ymd_and_hms(2026, 3, 4, 5, 6, 7).unwrap();
        let file = |folder: &str, template: &str| file(folder, template, "png", Path::new("/work/demo"), &time);
        let name = "Screenshot_<yyyy><MM><dd>_<HH><mm><ss>";
        for folder in ["", "~/Desktop", "~/Desktop/"] {
            assert_eq!(file(folder, name), Ok(desktop_folder().join("Screenshot_20260304_050607.png")));
        }
        assert_eq!(file("~/shots", " a.PNG "), Ok(home().join("shots/a.png")));
        assert_eq!(file("/shots", "<project>/<yy>-<zzz>-<other>.b"), Ok(absolute(Path::new("/shots/demo/26-000-<other>.b.png"))));
        for template in ["", "/a", "a/", "../a", "a:b"] {
            assert!(file("/shots", template).is_err(), "{template}");
        }
    }

    #[test]
    fn avoids_existing_files() {
        let folder = std::env::temp_dir().join(format!("winc-save-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.png");
        assert_eq!(unused(file.clone()), file);
        std::fs::write(&file, "").unwrap();
        std::fs::write(folder.join("a (1).png"), "").unwrap();
        assert_eq!(unused(file), folder.join("a (2).png"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
