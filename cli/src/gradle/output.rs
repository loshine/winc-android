//! 运行 Gradle，在终端中照常显示它的输出，同时留一份用来找出其中的错误。

use std::fs::File;
use std::io::{self, Read, Write};
use std::process::{Command, ExitStatus};
use std::sync::LazyLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use regex::{Captures, Regex};

use crate::util::spawn;

/// 进程结束后，这么久没有新的输出就不再等待。
const IDLE: Duration = Duration::from_millis(100);

/// 返回退出状态与输出的文字，其中没有颜色等控制序列。
pub fn run(mut command: Command) -> io::Result<(ExitStatus, String)> {
    let (mut reader, writer) = platform::open()?;
    command.stdout(writer.try_clone()?).stderr(writer.try_clone()?);
    platform::prepare(&mut command);
    // Gradle 被取消时会恢复光标等，等它输出完再结束。
    let interrupt = platform::Interrupt::hold();
    let mut child = command.spawn()?;
    // `command` 仍持有写入的一端。
    drop(command);
    let (sender, receiver) = mpsc::channel();
    spawn("gradle-output", move || {
        let mut buffer = [0; 8192];
        while let Ok(count @ 1..) = reader.read(&mut buffer) {
            if sender.send(buffer[..count].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut output = Vec::new();
    // Gradle 的守护进程可能一直占用写入的一端，因此不能等到读完。自己也保留一份，避免关闭时丢失还没读出的内容。
    let status = loop {
        match receiver.recv_timeout(IDLE) {
            Ok(bytes) => {
                let mut stdout = io::stdout();
                // 终端已关闭时写不出去，没有别的事可做。
                let _ = stdout.write_all(&bytes).and_then(|()| stdout.flush());
                output.extend(bytes);
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(status) = child.try_wait()? {
                    break status;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break child.wait()?,
        }
        platform::resize(&writer);
    };
    interrupt.release();
    Ok((status, plain(&String::from_utf8_lossy(&output))))
}

/// 去掉控制序列。进度显示在固定的位置，因此移动光标视为换行。
fn plain(output: &str) -> String {
    static SEQUENCE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*([@-~])|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[^\[\]]|\r+\n?").unwrap());
    let replaced = SEQUENCE.replace_all(output, |sequence: &Captures| match sequence.get(1).map(|end| end.as_str()) {
        Some("m" | "K" | "J" | "h" | "l") => "",
        Some(_) => "\n",
        None if sequence[0].starts_with('\r') => "\n",
        None => "",
    });
    replaced.into_owned()
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::io::IsTerminal;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// 在终端中运行时用伪终端，Gradle 才会显示进度与颜色。
    pub fn open() -> io::Result<(File, File)> {
        if !io::stdout().is_terminal() {
            let (reader, writer) = io::pipe()?;
            return Ok((OwnedFd::from(reader).into(), OwnedFd::from(writer).into()));
        }
        let (mut master, mut slave) = (-1, -1);
        let none = std::ptr::null_mut();
        // SAFETY: 两个指针在调用期间有效，其余参数可以为空。
        if unsafe { libc::openpty(&raw mut master, &raw mut slave, none, none.cast(), none.cast()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: 描述符刚由 openpty 创建，没有其他所有者。
        let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
        // SAFETY: 描述符有效，termios 是只含整数的结构，全零有效，随后由 tcgetattr 填写。
        unsafe {
            for file in [&master, &slave] {
                libc::fcntl(file.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
            }
            // 换行由真正的终端转换。
            let mut mode: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(slave.as_raw_fd(), &raw mut mode) == 0 {
                mode.c_oflag &= !libc::OPOST;
                libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &raw const mode);
            }
        }
        resize(&slave);
        Ok((master, slave))
    }

    pub fn prepare(_: &mut Command) {}

    static INTERRUPTED: AtomicBool = AtomicBool::new(false);

    extern "C" fn on_interrupt(_: libc::c_int) {
        INTERRUPTED.store(true, Ordering::Relaxed);
    }

    /// 推迟处理 Ctrl+C。同一终端中的 Gradle 也会收到它，不受影响。
    pub struct Interrupt(libc::sigaction);

    impl Interrupt {
        pub fn hold() -> Self {
            // SAFETY: sigaction 全零有效，指针在调用期间有效，处理函数只写入原子变量。
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                let mut saved: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_interrupt as extern "C" fn(libc::c_int) as usize;
                action.sa_flags = libc::SA_RESTART;
                libc::sigaction(libc::SIGINT, &raw const action, &raw mut saved);
                Self(saved)
            }
        }

        /// 恢复原来的处理方式，期间按过 Ctrl+C 时现在处理。
        pub fn release(self) {
            // SAFETY: `self.0` 由 sigaction 填写。
            unsafe { libc::sigaction(libc::SIGINT, &raw const self.0, std::ptr::null_mut()) };
            if INTERRUPTED.swap(false, Ordering::Relaxed) {
                // SAFETY: 参数是有效的信号。
                unsafe { libc::raise(libc::SIGINT) };
            }
        }
    }

    /// 让伪终端与真正的终端一样大，不在终端中时没有作用。
    pub fn resize(slave: &File) {
        // SAFETY: winsize 是只含整数的结构，全零有效，指针在调用期间有效。
        unsafe {
            let mut size: libc::winsize = std::mem::zeroed();
            if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) == 0 {
                libc::ioctl(slave.as_raw_fd(), libc::TIOCSWINSZ, &raw const size);
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::io::OwnedHandle;

    /// Gradle 不在终端中时逐行显示进度。
    pub fn open() -> io::Result<(File, File)> {
        let (reader, writer) = io::pipe()?;
        Ok((OwnedHandle::from(reader).into(), OwnedHandle::from(writer).into()))
    }

    /// 不在终端中时 Java 使用系统的编码，而本程序的输出须为 UTF-8。前两项由 Java 19 起的版本使用，后两项由更早的使用。
    pub fn prepare(command: &mut Command) {
        let name = std::ffi::OsStr::new("GRADLE_OPTS");
        let set = command.get_envs().find(|(key, _)| key.eq_ignore_ascii_case(name)).and_then(|(_, value)| value.map(ToOwned::to_owned));
        let mut options = set.or_else(|| std::env::var_os(name)).unwrap_or_default();
        options.push(" -Dstdout.encoding=UTF-8 -Dstderr.encoding=UTF-8 -Dsun.stdout.encoding=UTF-8 -Dsun.stderr.encoding=UTF-8");
        command.env(name, options);
    }

    pub fn resize(_: &File) {}

    /// 不需要推迟：Gradle 不改变控制台的状态。
    pub struct Interrupt;

    impl Interrupt {
        pub fn hold() -> Self {
            Self
        }

        pub fn release(self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_control_sequences() {
        let output = "\x1b[1m> Task :a\x1b[m\x1b[0K\r\n<==> 5%\x1b[7D\x1b[1Be: file\x1b[31m x\x1b[0K\n\x1b]8;;u\x1b\\link\x1b]8;;\x07";
        assert_eq!(plain(output), "> Task :a\n<==> 5%\n\ne: file x\nlink");
    }

    #[cfg(unix)]
    #[test]
    fn collects_output() {
        let mut command = Command::new("sh");
        // 留在后台的进程仍占用输出，不应等待它。
        command.args(["-c", "sleep 20 & echo out; echo err >&2; exit 3"]);
        let start = std::time::Instant::now();
        let (status, output) = run(command).unwrap();
        assert_eq!((status.code(), &*output), (Some(3), "out\nerr\n"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
