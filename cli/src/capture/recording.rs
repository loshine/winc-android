//! 录屏的两个进程：一个在终端中显示时长，另一个录制，见 [`Recorder`]。

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::capture::RECORDER;
use crate::capture::recorder::{Progress, Recorder, failure};
use crate::desktop;
use crate::ui::console;
use crate::ui::terminal;
use crate::util::spawn;

/// 录制进程在标准输出中写一行表示已经开始，内容是设备的名称。
/// 随后的这一行表示录制已经结束，正在取回录像。最后是保存的位置。
const SAVING: &str = "saving";

enum Event {
    /// 录制进程输出的一行。
    Line(String),
    /// 录制进程已关闭输出。
    End,
    /// 用户按下了停止的按键。
    Stop,
}

/// 启动录制进程，显示时长并等待结果。关闭终端时本进程直接结束，来不及取回录像，
/// 因此由不受影响的进程录制：本进程结束后它的标准输入关闭，随即停止录制并保存。
pub fn run() -> Result<String, String> {
    let failed = |e: io::Error| failure(&e.to_string());
    #[cfg(unix)]
    exit_with_parent();
    let mut command = Command::new(std::env::current_exe().map_err(failed)?);
    // 选项与本进程相同，只换掉子命令。
    command.arg(RECORDER).args(std::env::args_os().skip(2));
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // 标准输入留在 `child` 中，关闭后录制会立即停止。
    let mut child = spawn_detached(&mut command).map_err(failed)?;
    let (sender, events) = mpsc::channel();
    if let Some(output) = child.stdout.take() {
        let sender = sender.clone();
        spawn("recorder", move || {
            for line in BufReader::new(output).lines().map_while(io::Result::ok) {
                let _ = sender.send(Event::Line(line));
            }
            let _ = sender.send(Event::End);
        });
    }
    // 没有启用终端时 Winc 在后台运行命令，此时只等待结果。
    let screen = Screen::enter(sender);

    let mut begun = false;
    let mut started: Option<Instant> = None;
    let mut result = String::new();
    loop {
        let event = match started {
            Some(started) => {
                let elapsed = started.elapsed();
                screen.show(&clock(elapsed));
                events.recv_timeout(Duration::from_secs(elapsed.as_secs() + 1).saturating_sub(elapsed))
            }
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match event {
            Ok(Event::Line(line)) if line == SAVING => {
                started = None;
                screen.finish_line();
                screen.show("Saving…");
                // 恢复后可以按 Ctrl+C 离开，录像仍会保存。
                screen.restore();
            }
            Ok(Event::Line(line)) if !begun => {
                screen.show(&format!("Recording {line}. To stop and save, press Enter or Ctrl+C in this terminal."));
                screen.finish_line();
                started = Some(Instant::now());
                begun = true;
            }
            Ok(Event::Line(line)) => result = line,
            Ok(Event::Stop) => {
                if let Some(input) = &mut child.stdin {
                    // 写不出去说明录制已经结束。
                    let _ = input.write_all(b"\n");
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    screen.show("");
    let output = child.wait_with_output().map_err(failed)?;
    if output.status.success() {
        Ok(format!("Saved to {result}\n"))
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// 在录制进程中运行。标准输入中的一行表示停止录制，关闭表示显示时长的进程已经结束，也要停止。
/// `finish` 处理保存的文件，返回显示给用户的文字。
pub fn serve(device: &str, recorder: Recorder, finish: impl FnOnce(&Path) -> Result<String, String>) -> Result<String, String> {
    let recorder = Arc::new(recorder);
    let alone = Arc::new(AtomicBool::new(false));
    let (other, closed) = (recorder.clone(), alone.clone());
    spawn("stop", move || {
        for _ in io::stdin().lock().lines().map_while(io::Result::ok) {
            other.stop();
        }
        // 读取出错与关闭相同。
        closed.store(true, Ordering::SeqCst);
        other.stop();
    });
    let recorded = recorder.run(|progress| {
        let line = match progress {
            Progress::Started => device,
            Progress::Saving => SAVING,
        };
        // 显示时长的进程可能已经结束。
        let _ = writeln!(io::stdout(), "{line}");
    });
    let result = recorded.and_then(|file| finish(&file));
    // 没有进程读取输出，只能自行告知失败。
    if let Err(message) = &result
        && alone.load(Ordering::SeqCst)
        && let Err(e) = desktop::alert(message)
    {
        crate::log::warn(message, e);
    }
    result
}

/// 只重写最后一行，之前的输出保留在终端中。
struct Screen {
    /// 不在终端中时为 `None`。
    mode: Option<console::Mode>,
}

impl Screen {
    fn enter(events: Sender<Event>) -> Self {
        let screen = Self { mode: console::enter_raw_mode().ok() };
        if screen.mode.is_some() {
            spawn("input", move || {
                let mut keys = [0; 64];
                while let Ok(count @ 1..) = console::read(&mut keys) {
                    if asks_to_stop(&keys[..count]) && events.send(Event::Stop).is_err() {
                        break;
                    }
                }
            });
        }
        screen.show("Starting…");
        screen
    }

    fn show(&self, text: &str) {
        self.write(&format!("\r\x1b[K{text}"));
    }

    fn finish_line(&self) {
        self.write("\r\n");
    }

    fn write(&self, text: &str) {
        if self.mode.is_some() {
            terminal::send(text);
        }
    }

    fn restore(&self) {
        if let Some(mode) = &self.mode {
            console::restore(mode);
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Enter 或 Ctrl+C。
fn asks_to_stop(keys: &[u8]) -> bool {
    keys.iter().any(|key| matches!(key, b'\r' | b'\n' | 0x03))
}

fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!("\x1b[31m●\x1b[0m {:02}:{:02}", seconds / 60, seconds % 60)
}

/// 退出 Winc 不会结束它在后台启动的命令，这时没有地方可以停止录制，因此随它一起结束。
#[cfg(unix)]
fn exit_with_parent() {
    // SAFETY: `getppid` 没有前提条件，也不会失败。
    let parent = || unsafe { libc::getppid() };
    let started = parent();
    spawn("parent", move || {
        while parent() == started {
            std::thread::sleep(Duration::from_secs(1));
        }
        std::process::exit(1);
    });
}

#[cfg(unix)]
fn spawn_detached(command: &mut Command) -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    let detach = || if unsafe { libc::setsid() } == -1 { Err(io::Error::last_os_error()) } else { Ok(()) };
    // SAFETY: `setsid` 可以在 fork 之后安全调用，闭包不访问其他状态。
    unsafe { command.pre_exec(detach) }.spawn()
}

#[cfg(windows)]
fn spawn_detached(command: &mut Command) -> io::Result<Child> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_time() {
        assert!(clock(Duration::from_millis(9_900)).ends_with(" 00:09"));
        assert!(clock(Duration::from_secs(1800)).ends_with(" 30:00"));
    }

    #[test]
    fn stops_on_enter_and_ctrl_c() {
        assert!(asks_to_stop(b"\r"));
        assert!(asks_to_stop(b"a\x03"));
        // 方向键与普通字符。
        assert!(!asks_to_stop(b"\x1b[A q"));
    }
}
