//! 各系统中控制台的原始模式、输入与信号。

pub use platform::{Mode, enter_raw_mode, read, restore, watch};

#[cfg(unix)]
mod platform {
    use std::io::{self, IsTerminal, Read};
    use std::sync::atomic::{AtomicI32, Ordering};

    use crate::util::spawn;

    pub type Mode = libc::termios;

    pub fn enter_raw_mode() -> io::Result<Mode> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err(io::Error::other("This command needs to run in a terminal."));
        }
        // SAFETY: termios 是只含整数的结构，全零有效，随后由 tcgetattr 填写。
        let mut mode: Mode = unsafe { std::mem::zeroed() };
        // SAFETY: 指针在调用期间有效。
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &raw mut mode) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut raw = mode;
        // SAFETY: 指针在调用期间有效，`raw` 已初始化。
        if unsafe {
            libc::cfmakeraw(&raw mut raw);
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw const raw)
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(mode)
    }

    pub fn restore(mode: &Mode) {
        // SAFETY: `mode` 来自 tcgetattr。
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, mode) };
    }

    /// 读取输入，结束时返回 0。
    pub fn read(buffer: &mut [u8]) -> io::Result<usize> {
        io::stdin().read(buffer)
    }

    /// 信号处理函数写入的管道。
    static PIPE: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_signal(signal: libc::c_int) {
        let byte = signal as u8;
        // SAFETY: write 可以在信号处理函数中调用，指针在调用期间有效。
        unsafe { libc::write(PIPE.load(Ordering::Relaxed), (&raw const byte).cast(), 1) };
    }

    /// 窗口大小变化时调用 `on_resize`，被要求退出时调用 `on_quit`。
    pub fn watch(on_resize: impl Fn() + Send + 'static, on_quit: impl Fn() + Send + 'static) {
        let mut ends = [0; 2];
        // SAFETY: 数组可容纳两个描述符。
        if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
            crate::log::warn("Failed to watch signals", io::Error::last_os_error());
            return;
        }
        for end in ends {
            // 不让 adb 等子进程继承。
            // SAFETY: 描述符刚由 pipe 创建。
            unsafe { libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        PIPE.store(ends[1], Ordering::Relaxed);
        for signal in [libc::SIGWINCH, libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            // SAFETY: 处理函数只使用可以在信号中调用的 write。
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
                action.sa_flags = libc::SA_RESTART;
                libc::sigaction(signal, &raw const action, std::ptr::null_mut());
            }
        }
        spawn("signals", move || {
            let mut byte = 0u8;
            // SAFETY: 缓冲区可容纳一个字节。
            while unsafe { libc::read(ends[0], (&raw mut byte).cast(), 1) } == 1 {
                if libc::c_int::from(byte) == libc::SIGWINCH {
                    on_resize();
                } else {
                    on_quit();
                }
            }
        });
    }
}

#[cfg(windows)]
mod platform {
    use std::collections::VecDeque;
    use std::io;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{HANDLE, TRUE};
    use windows_sys::Win32::System::Console::{
        DISABLE_NEWLINE_AUTO_RETURN, ENABLE_EXTENDED_FLAGS, ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT,
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, ReadConsoleW, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        SetConsoleCtrlHandler, SetConsoleMode,
    };

    use crate::util::spawn;

    /// 输入与输出原来的模式。
    pub struct Mode(u32, u32);

    fn input() -> HANDLE {
        // SAFETY: 参数是规定的常量。
        unsafe { GetStdHandle(STD_INPUT_HANDLE) }
    }

    fn output() -> HANDLE {
        // SAFETY: 参数是规定的常量。
        unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }
    }

    fn mode(handle: HANDLE) -> io::Result<u32> {
        let mut mode = 0;
        // SAFETY: 指针在调用期间有效，句柄无效时函数返回 0。
        if unsafe { GetConsoleMode(handle, &raw mut mode) } == 0 {
            return Err(io::Error::other("This command needs to run in a terminal."));
        }
        Ok(mode)
    }

    fn set_mode(handle: HANDLE, mode: u32) {
        // SAFETY: 句柄无效时函数返回 0，不影响其他状态。
        if unsafe { SetConsoleMode(handle, mode) } == 0 {
            crate::log::warn("Failed to set the console mode", io::Error::last_os_error());
        }
    }

    /// 让控制台把按键与鼠标按 VT 序列原样交给程序。
    pub fn enter_raw_mode() -> io::Result<Mode> {
        let saved = Mode(mode(input())?, mode(output())?);
        set_mode(input(), ENABLE_EXTENDED_FLAGS | ENABLE_VIRTUAL_TERMINAL_INPUT);
        set_mode(output(), saved.1 | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN);
        Ok(saved)
    }

    pub fn restore(mode: &Mode) {
        set_mode(input(), mode.0);
        set_mode(output(), mode.1);
    }

    /// 读取输入并转为 UTF-8。标准库把 Ctrl+Z 当作输入结束，因此直接调用系统接口。
    pub fn read(buffer: &mut [u8]) -> io::Result<usize> {
        /// 已读出但放不进 `buffer` 的字节，以及被拆开的代理对的前一半。
        static REST: Mutex<(VecDeque<u8>, Option<u16>)> = Mutex::new((VecDeque::new(), None));
        let mut rest = REST.lock().unwrap_or_else(|e| e.into_inner());
        while rest.0.is_empty() {
            let mut units = [0u16; 1024];
            let mut count = 0;
            // SAFETY: 缓冲区可容纳给定的单元数。
            let read = unsafe { ReadConsoleW(input(), units.as_mut_ptr().cast(), units.len() as u32, &raw mut count, std::ptr::null()) };
            if read == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut text: Vec<u16> = rest.1.take().into_iter().chain(units[..count as usize].iter().copied()).collect();
            rest.1 = text.pop_if(|unit| (0xD800..0xDC00).contains(unit));
            rest.0.extend(String::from_utf16_lossy(&text).into_bytes());
        }
        let count = buffer.len().min(rest.0.len());
        for (to, byte) in buffer.iter_mut().zip(rest.0.drain(..count)) {
            *to = byte;
        }
        Ok(count)
    }

    static ON_QUIT: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    unsafe extern "system" fn on_control(_: u32) -> windows_sys::core::BOOL {
        if let Some(on_quit) = ON_QUIT.get() {
            on_quit();
        }
        // 返回后系统会结束进程，留出保存状态的时间。
        std::thread::sleep(Duration::from_secs(3));
        TRUE
    }

    /// 窗口大小可能变化时调用 `on_resize`，被要求退出时调用 `on_quit`。
    pub fn watch(on_resize: impl Fn() + Send + 'static, on_quit: impl Fn() + Send + Sync + 'static) {
        let _ = ON_QUIT.set(Box::new(on_quit));
        // SAFETY: 处理函数在进程存续期间一直有效。
        unsafe { SetConsoleCtrlHandler(Some(on_control), TRUE) };
        // 控制台没有窗口大小变化的信号，改为定期询问。
        spawn("resize", move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                on_resize();
            }
        });
    }
}
