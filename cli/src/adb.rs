//! 查找并运行 adb。

use std::fmt;
use std::fs;
use std::io::{self, PipeReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::util::{env, home, regex, spawn};

/// 找不到 adb 时给用户的说明。
pub const NOT_FOUND: &str = "adb was not found. Set the Android SDK location in the plugin settings.";

/// 仍在运行的子进程，退出时一并结束。
static RUNNING: Mutex<Vec<Arc<Mutex<Child>>>> = Mutex::new(Vec::new());

#[derive(Clone)]
pub struct Adb {
    program: PathBuf,
}

/// 运行 adb 命令失败的原因。
#[derive(Debug)]
pub enum Error {
    Timeout,
    Io(io::Error),
    /// adb 报告的错误信息。
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Timeout => f.write_str("adb did not respond in time"),
            Self::Io(e) => e.fmt(f),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// 持续运行的 adb 命令，丢弃时结束。
pub struct Running {
    child: Arc<Mutex<Child>>,
    pub input: Option<ChildStdin>,
    pub output: PipeReader,
}

/// 用来从其他线程结束命令。
#[derive(Clone)]
pub struct Stopper(Arc<Mutex<Child>>);

impl Stopper {
    pub fn stop(&self) {
        stop(&self.0);
    }
}

fn stop(child: &Mutex<Child>) {
    // 已经结束的进程会返回错误，不需要处理。
    let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
}

impl Running {
    /// 等待命令结束，应在读完输出后调用。
    pub fn wait(&self) -> io::Result<ExitStatus> {
        self.child.lock().unwrap_or_else(|e| e.into_inner()).wait()
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(self.child.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        stop(&self.child);
        let _ = self.wait();
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).retain(|other| !Arc::ptr_eq(other, &self.child));
    }
}

/// 结束所有仍在运行的命令。
pub fn stop_all() {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).iter().for_each(|child| stop(child));
}

impl Adb {
    /// 依次在设置、环境变量、`local.properties`、默认目录和 `PATH` 中查找。
    pub fn find(sdk: Option<&str>, project: &Path) -> Option<Self> {
        let home = home();
        let sdk = sdk.map(|sdk| sdk.strip_prefix("~/").map_or_else(|| PathBuf::from(sdk), |rest| home.join(rest)));
        let roots = [
            sdk,
            env("ANDROID_HOME").map(PathBuf::from),
            env("ANDROID_SDK_ROOT").map(PathBuf::from),
            sdk_dir(&project.join("local.properties")).map(PathBuf::from),
            Some(home.join("Library/Android/sdk")),
            Some(home.join("Android/Sdk")),
            env("LOCALAPPDATA").map(|folder| Path::new(&folder).join("Android/Sdk")),
        ];
        let folders = roots.into_iter().flatten().filter(|root| !root.as_os_str().is_empty()).map(|root| root.join("platform-tools"));
        find_program("adb", folders.chain(path_folders())).map(|program| Self { program })
    }

    /// 启动一个持续运行的 adb 命令，标准错误并入标准输出。
    pub fn start(&self, args: &[&str]) -> io::Result<Running> {
        let (output, writer) = io::pipe()?;
        let mut child = {
            // `Command` 持有管道的写入端，离开作用域后只有子进程持有，进程结束时才能读到末尾。
            let mut command = Command::new(&self.program);
            command.args(args).stdin(Stdio::piped()).stdout(writer.try_clone()?).stderr(writer);
            command.spawn()?
        };
        let input = child.stdin.take();
        let child = Arc::new(Mutex::new(child));
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).push(child.clone());
        Ok(Running { child, input, output })
    }

    /// 运行命令并返回输出。
    pub fn run(&self, timeout: Duration, args: &[&str]) -> Result<String, Error> {
        self.run_bytes(timeout, args).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// 运行命令并返回未经转换的输出。
    pub fn run_bytes(&self, timeout: Duration, args: &[&str]) -> Result<Vec<u8>, Error> {
        let mut running = self.start(args)?;
        running.input = None;
        let mut output = running.output.try_clone()?;
        let (sender, receiver) = mpsc::channel();
        spawn("output", move || {
            let mut bytes = Vec::new();
            // 读取中断时返回已读到的部分，是否成功由退出码决定。
            let _ = output.read_to_end(&mut bytes);
            let _ = sender.send(bytes);
        });
        // 命令结束时输出随之关闭。
        let bytes = receiver.recv_timeout(timeout).map_err(|_| Error::Timeout)?;
        let status = running.wait()?;
        if status.success() {
            return Ok(bytes);
        }
        let text = String::from_utf8_lossy(&bytes);
        if text.trim().is_empty() {
            Err(Error::Failed(format!("adb exited with {status}")))
        } else {
            Err(Error::Failed(text.trim().to_owned()))
        }
    }
}

/// `PATH` 中的目录。
pub fn path_folders() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).filter(|folder| !folder.as_os_str().is_empty()).collect())
        .unwrap_or_default()
}

/// 在各目录中查找可执行文件。
pub fn find_program(name: &str, folders: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    folders.into_iter().map(|folder| folder.join(&name)).find(|file| is_executable(file))
}

#[cfg(unix)]
fn is_executable(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(file).is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(file: &Path) -> bool {
    file.is_file()
}

/// `local.properties` 中的 `sdk.dir`，其中的冒号与反斜杠是转义过的。
fn sdk_dir(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    let value = regex!(r"(?m)^[ \t\f]*sdk\.dir[ \t\f]*[=:][ \t\f]*(.+?)\r?$").captures_iter(&text).last()?;
    Some(regex!(r"\\(.)").replace_all(&value[1], "$1").into_owned())
}
