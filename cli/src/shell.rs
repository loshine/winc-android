//! 用户终端中的环境变量。
//!
//! 从桌面启动的 Winc 没有 shell 配置文件设置的变量，如 `JAVA_HOME` 与 mise、SDKMAN 加入的 `PATH`。
//! 与 Android Studio 相同，启动一次登录 shell 来读取。在项目的目录中启动，因此按目录切换版本的工具也有效。

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::sdk::split_path;

/// 内部使用的子命令，由 shell 运行，输出它的环境变量。
pub const PRINT: &str = "print-environment";

pub struct Environment(HashMap<OsString, OsString>);

impl Environment {
    /// 读取失败时只含本进程的变量。
    pub fn of_folder(folder: &Path) -> Self {
        let mut variables: HashMap<_, _> = std::env::vars_os().collect();
        match platform::read(folder) {
            Ok(found) => variables.extend(found),
            Err(e) => crate::log::warn("Failed to read the shell environment", e),
        }
        Self(variables)
    }

    /// 未设置或为空时返回 `None`。
    pub fn get(&self, name: &str) -> Option<&OsStr> {
        let found = if cfg!(windows) {
            // 变量名不分大小写，`PATH` 通常写作 `Path`。
            self.0.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value)
        } else {
            self.0.get(OsStr::new(name))
        };
        found.map(OsString::as_os_str).filter(|value| !value.is_empty())
    }

    pub fn path_folders(&self) -> Vec<PathBuf> {
        self.get("PATH").map(split_path).unwrap_or_default()
    }

    pub fn variables(&self) -> impl Iterator<Item = (&OsString, &OsString)> {
        self.0.iter()
    }
}

pub use platform::print;

#[cfg(unix)]
mod platform {
    use std::ffi::{OsStr, OsString};
    use std::io::{self, Read, Write};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    use crate::process::spawn_detached;
    use crate::util::{env, quote, spawn};

    /// 配置文件也可能输出文字，结果在两个标记之间。
    const MARK: &[u8] = b"\0@@winc-environment@@\0";
    const TIMEOUT: Duration = Duration::from_secs(10);
    /// 属于那个 shell 自己的变量。
    const OWN: [&str; 6] = ["SHLVL", "PWD", "OLDPWD", "_", "TERM", "COLUMNS"];

    pub fn read(folder: &Path) -> io::Result<Vec<(OsString, OsString)>> {
        let shell = env("SHELL").unwrap_or_else(|| String::from("/bin/sh"));
        let program = quote(&std::env::current_exe()?.to_string_lossy());
        let mut command = Command::new(shell);
        // 许多工具只在交互式 shell 的配置文件中设置。
        command.args(["-l", "-i", "-c", &format!("{program} {}", super::PRINT)]).current_dir(folder);
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // 交互式 shell 会争用终端，因此与终端脱离。
        let mut child = spawn_detached(&mut command)?;
        let output = child.stdout.take();
        let (sender, receiver) = mpsc::channel();
        spawn("environment", move || drop(sender.send(output.map(read_marked))));
        let result = receiver.recv_timeout(TIMEOUT);
        // 配置文件启动的程序可能仍占用输出，不等待它们。
        let _ = child.kill();
        let _ = child.wait();
        let bytes = result.map_err(io::Error::other)?.ok_or(io::ErrorKind::BrokenPipe)??;
        Ok(parse(&bytes))
    }

    /// 读到第二个标记为止。
    fn read_marked(mut output: impl Read) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut buffer = [0; 8192];
        loop {
            if let Some(found) = between_marks(&bytes) {
                return Ok(found.to_vec());
            }
            match output.read(&mut buffer)? {
                0 => return Err(io::Error::other("the shell did not print its environment")),
                length => bytes.extend_from_slice(&buffer[..length]),
            }
        }
    }

    fn between_marks(bytes: &[u8]) -> Option<&[u8]> {
        let find = |bytes: &[u8]| bytes.windows(MARK.len()).position(|window| window == MARK);
        let rest = &bytes[find(bytes)? + MARK.len()..];
        Some(&rest[..find(rest)?])
    }

    fn parse(bytes: &[u8]) -> Vec<(OsString, OsString)> {
        let entries = bytes.split(|byte| *byte == 0).filter_map(|entry| {
            let index = entry.iter().position(|byte| *byte == b'=')?;
            Some((OsStr::from_bytes(&entry[..index]), OsStr::from_bytes(&entry[index + 1..])))
        });
        entries.filter(|(name, _)| !OWN.iter().any(|own| name == own)).map(|(name, value)| (name.to_owned(), value.to_owned())).collect()
    }

    /// 子命令 [`super::PRINT`]。
    pub fn print() -> Result<String, String> {
        let mut bytes = MARK.to_vec();
        for (name, value) in std::env::vars_os() {
            bytes.extend(name.into_vec());
            bytes.push(b'=');
            bytes.extend(value.into_vec());
            bytes.push(0);
        }
        bytes.extend(MARK);
        io::stdout().write_all(&bytes).map(|()| String::new()).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_marked_environment() {
            let mut output = b"Welcome!\n".to_vec();
            output.extend(MARK);
            output.extend(b"A=1=2\0PWD=/x\0B=line\nline\0");
            assert!(read_marked(&*output).is_err());
            output.extend(MARK);
            output.extend(b"bye");
            let found = parse(&read_marked(&*output).unwrap());
            assert_eq!(found, [("A", "1=2"), ("B", "line\nline")].map(|(name, value)| (name.into(), value.into())));
        }
    }
}

/// Windows 上从桌面启动的程序已有用户设置的变量。
#[cfg(not(unix))]
mod platform {
    use std::ffi::OsString;
    use std::io;
    use std::path::Path;

    pub fn read(_: &Path) -> io::Result<Vec<(OsString, OsString)>> {
        Ok(Vec::new())
    }

    pub fn print() -> Result<String, String> {
        Ok(String::new())
    }
}
