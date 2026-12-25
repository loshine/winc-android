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

/// 不让启动的进程继承本进程的标准输入输出，在启动任何进程之前调用。
///
/// Windows 上子进程会继承所有可继承的句柄，包括没有传给它的。Gradle 的守护进程与 adb 的服务在本进程结束后仍在运行，
/// 会一直占用 Winc 读取输出的管道，使它等不到结束。需要共用时标准库另外复制一份，不受影响。
#[cfg(windows)]
pub fn keep_handles() {
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for kind in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: 没有这个句柄时调用失败，没有其他影响。
        unsafe { SetHandleInformation(GetStdHandle(kind), HANDLE_FLAG_INHERIT, 0) };
    }
}
