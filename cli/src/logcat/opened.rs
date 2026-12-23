//! 记录各个 Logcat 正在查看哪台设备，避免每次运行应用都多打开一个。
//!
//! 每个 Logcat 共享地锁定设备对应的文件，进程结束时锁自动释放。

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use crate::util::hash;

/// `device` 见 [`crate::device::Device::id`]。
fn file(folder: &Path, project: &Path, device: &str) -> PathBuf {
    folder.join("opened").join(format!("{:x}-{:x}.lock", hash(&project.to_string_lossy()), hash(device)))
}

/// 丢弃时取消标记。
pub struct Mark(File);

impl Drop for Mark {
    fn drop(&mut self) {
        // 只关闭文件不够：此刻正在启动的子进程可能还持有它。失败时由系统在进程结束时释放。
        let _ = self.0.unlock();
    }
}

/// 标记正在查看这台设备。
pub fn mark(folder: &Path, project: &Path, device: &str) -> io::Result<Mark> {
    let path = file(folder, project, device);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let lock = File::create(path)?;
    lock.lock_shared()?;
    Ok(Mark(lock))
}

/// 是否已有 Logcat 正在查看这个项目与设备。
pub fn is_opened(folder: &Path, project: &Path, device: &str) -> bool {
    let Ok(lock) = File::open(file(folder, project, device)).map(Mark) else { return false };
    matches!(lock.0.try_lock(), Err(TryLockError::WouldBlock))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_devices() {
        let folder = std::env::temp_dir().join(format!("winc-opened-{}", std::process::id()));
        let opened = |device| is_opened(&folder, Path::new("/p"), device);
        assert!(!opened("a"));
        let first = mark(&folder, Path::new("/p"), "a").unwrap();
        let second = mark(&folder, Path::new("/p"), "a").unwrap();
        assert!(opened("a") && !opened("b") && !is_opened(&folder, Path::new("/q"), "a"));
        drop(first);
        assert!(opened("a"));
        drop(second);
        assert!(!opened("a"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
