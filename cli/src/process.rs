//! 启动不随本进程结束的进程。

use std::io;
use std::process::{Child, Command};

/// 关闭终端时，启动的进程不受影响。
#[cfg(unix)]
pub fn spawn_detached(command: &mut Command) -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    let detach = || if unsafe { libc::setsid() } == -1 { Err(io::Error::last_os_error()) } else { Ok(()) };
    // SAFETY: `setsid` 可以在 fork 之后安全调用，闭包不访问其他状态。
    unsafe { command.pre_exec(detach) }.spawn()
}

/// 关闭终端时，启动的进程不受影响。
#[cfg(windows)]
pub fn spawn_detached(command: &mut Command) -> io::Result<Child> {
    use std::os::windows::process::CommandExt;
    const NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const NO_WINDOW: u32 = 0x0800_0000;
    // 所在的作业可能不允许脱离。
    command
        .creation_flags(NEW_PROCESS_GROUP | NO_WINDOW | BREAKAWAY_FROM_JOB)
        .spawn()
        .or_else(|_| command.creation_flags(NEW_PROCESS_GROUP | NO_WINDOW).spawn())
}
