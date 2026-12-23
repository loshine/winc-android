//! 记录各个 Logcat 正在查看哪台设备，避免每次运行应用都多打开一个。
//!
//! 每个 Logcat 共享地锁定设备对应的文件，进程结束时锁自动释放。

use std::collections::BTreeSet;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use crate::util::digest;

/// `device` 见 [`crate::device::Device::id`]，`application_id` 为空时表示项目的所有应用。
fn file(folder: &Path, project: &Path, device: &str, application_id: &str) -> PathBuf {
    let shown = digest(&format!("{device}\n{application_id}"));
    folder.join("opened").join(format!("{}-{shown}.lock", digest(&project.to_string_lossy())))
}

/// 丢弃时取消标记。
pub struct Mark(Vec<File>);

impl Drop for Mark {
    fn drop(&mut self) {
        for file in &self.0 {
            // 只关闭文件不够：此刻正在启动的子进程可能还持有它。失败时由系统在进程结束时释放。
            let _ = file.unlock();
        }
    }
}

/// 标记正在查看这台设备。`only` 是仅有的包名，见 [`crate::project::Project::fixed_ids`]。
pub fn mark(folder: &Path, project: &Path, device: &str, only: Option<&BTreeSet<String>>) -> io::Result<Mark> {
    fs::create_dir_all(folder.join("opened"))?;
    let ids = only.map_or_else(|| vec![""], |ids| ids.iter().map(String::as_str).collect());
    let mut mark = Mark(Vec::new());
    for id in ids {
        let lock = File::create(file(folder, project, device, id))?;
        lock.lock_shared()?;
        mark.0.push(lock);
    }
    Ok(mark)
}

/// 是否已有 Logcat 正在查看这个项目与设备，并且包含 `application_id`。
pub fn is_opened(folder: &Path, project: &Path, device: &str, application_id: &str) -> bool {
    ["", application_id].iter().any(|id| {
        let Ok(lock) = File::open(file(folder, project, device, id)) else { return false };
        let opened = matches!(lock.try_lock(), Err(TryLockError::WouldBlock));
        drop(Mark(vec![lock]));
        opened
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_devices() {
        let folder = std::env::temp_dir().join(format!("winc-opened-{}", std::process::id()));
        let opened = |device| is_opened(&folder, Path::new("/p"), device, "com.a");
        assert!(!opened("a"));
        let first = mark(&folder, Path::new("/p"), "a", None).unwrap();
        let second = mark(&folder, Path::new("/p"), "a", None).unwrap();
        assert!(opened("a") && !opened("b") && !is_opened(&folder, Path::new("/q"), "a", "com.a"));
        drop(first);
        assert!(opened("a"));
        drop(second);
        assert!(!opened("a"));
        // 只包含指定的包名。
        let only = mark(&folder, Path::new("/p"), "a", Some(&BTreeSet::from([String::from("com.a"), String::from("com.b")]))).unwrap();
        assert!(opened("a") && !is_opened(&folder, Path::new("/p"), "a", "com.c"));
        drop(only);
        assert!(!opened("a"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
