//! 追踪一台设备上的进程名。
//!
//! 在同一个 adb shell 中定期执行 `ps`，遇到未知进程时立即再查一次。每次新开 adb shell 都会让 adbd 写一条日志，
//! 混进用户正在看的内容。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, BufRead, BufReader, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::adb::{Adb, Stopper};
use crate::logcat::message::{Message, Names, Proc};
use crate::util::{regex, spawn};

const INTERVAL: Duration = Duration::from_secs(2);
const MIN_INTERVAL: Duration = Duration::from_millis(300);
/// 进程由 zygote 派生后过一会儿才改名，这段时间内的名称不算数。
const SETTLE: Duration = Duration::from_secs(10);
const TEMPORARY: [&str; 7] = ["zygote", "zygote64", "usap32", "usap64", "<pre-initialized>", "app_process", "app_process64"];
const MAX_DEAD: usize = 1000;
const END: &str = "@@winc-end@@";

pub enum Change {
    /// 已有消息的进程查到了名称，或名称有变化。
    Renamed,
    Started {
        pid: i32,
        application_id: Arc<str>,
    },
    Ended {
        pid: i32,
        application_id: Arc<str>,
    },
}

#[derive(Default)]
struct Table {
    processes: HashMap<i32, Arc<Proc>>,
    alive: BTreeSet<i32>,
    /// 遇到未知进程，需要立即查询。
    wanted: bool,
    /// 日志中说明了已有消息的进程的名称，还没有通知。
    renamed: bool,
    /// 首次查询已经完成，或查询已停止。
    ready: bool,
    stopped: bool,
    process: Option<Stopper>,
}

#[derive(Default)]
struct Shared {
    table: Mutex<Table>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(&self, table: MutexGuard<'a, Table>, timeout: Duration, condition: impl Fn(&Table) -> bool) -> MutexGuard<'a, Table> {
        self.changed.wait_timeout_while(table, timeout, |table| !condition(table)).unwrap_or_else(|e| e.into_inner()).0
    }

    fn update(&self, edit: impl FnOnce(&mut Table)) {
        edit(&mut self.lock());
        self.changed.notify_all();
    }
}

#[derive(Clone)]
pub struct ProcessMonitor {
    shared: Arc<Shared>,
}

impl ProcessMonitor {
    /// `sdk` 是设备的 API 级别。
    pub fn start(adb: Adb, serial: String, sdk: i32, mut on_change: impl FnMut(Change) + Send + 'static) -> Self {
        let monitor = Self { shared: Arc::default() };
        let shared = monitor.shared.clone();
        spawn("processes", move || {
            if let Err(e) = poll(&adb, &serial, sdk, &shared, &mut on_change)
                && !shared.lock().stopped
            {
                crate::log::warn("Process tracking stopped", e);
            }
            shared.update(|table| {
                table.ready = true;
                table.stopped = true;
            });
        });
        monitor
    }

    pub fn stop(&self) {
        self.shared.update(|table| {
            table.stopped = true;
            if let Some(process) = table.process.take() {
                process.stop();
            }
        });
    }

    /// 等待首次查询完成，使积压的日志一开始就带有进程名。
    pub fn wait_first(&self) {
        drop(self.shared.wait(self.shared.lock(), Duration::from_secs(3), |table| table.ready || table.stopped));
    }

    /// 从系统记录的进程启动日志中得知名称。启动后很快结束的进程，`ps` 往往查不到。
    pub fn observe(&self, message: &Message) {
        if message.tag != "ActivityManager" {
            return;
        }
        if let Some((pid, name)) = started(&message.text) {
            self.shared.update(|table| table.name(pid, name));
        }
    }

    /// 返回进程，首次遇到时先以 `pid-N` 命名并立即查询。
    pub fn get(&self, pid: i32) -> Arc<Proc> {
        let mut table = self.shared.lock();
        let create = || if pid == 0 { Proc::new(0, Names::of_process("kernel", true)) } else { Proc::unknown(pid) };
        let proc = table.processes.entry(pid).or_insert_with(create).clone();
        if !table.wanted && !proc.names().resolved && proc.created_at.elapsed() < SETTLE {
            table.wanted = true;
            self.shared.changed.notify_all();
        }
        proc
    }
}

impl Table {
    /// 仍在运行的进程以 `ps` 查到的名称为准，它的进程号之前可能属于其他进程。
    fn name(&mut self, pid: i32, name: &str) {
        let known = self.processes.get(&pid);
        let old = known.map(|proc| proc.names());
        match (known, old) {
            (Some(_), Some(old)) if old.resolved && (self.alive.contains(&pid) || *old.process_name == *name) => {}
            (Some(proc), Some(old)) if !old.resolved => {
                proc.rename(Names::of_process(name, true));
                // `ps` 可能已经以临时的名称见过它，查到真正的名称时才算启动。
                self.alive.remove(&pid);
                self.renamed = true;
                self.wanted = true;
            }
            _ => {
                self.processes.insert(pid, Proc::new(pid, Names::of_process(name, true)));
            }
        }
    }
}

/// 形如 `Start proc 1234:com.a:remote/u0a12 for …`，Android 5 为 `Start proc com.a for …: pid=1234 …`。
fn started(text: &str) -> Option<(i32, &str)> {
    if let Some(found) = regex!(r"^Start proc (\d+):([^/\s]+)/").captures(text) {
        let (_, [pid, name]) = found.extract();
        return Some((pid.parse().ok()?, name));
    }
    let (_, [name, pid]) = regex!(r"^Start proc (\S+) for .*: pid=(\d+) ").captures(text)?.extract();
    Some((pid.parse().ok()?, name))
}

fn poll(adb: &Adb, serial: &str, sdk: i32, shared: &Shared, on_change: &mut impl FnMut(Change)) -> io::Result<()> {
    let mut running = adb.start(&["-s", serial, "shell"])?;
    shared.lock().process = Some(running.stopper());
    let Some(mut out) = running.input.take() else { return Ok(()) };
    let list = if sdk >= 26 { "ps -A -o PID,NAME" } else { "ps" };
    let command = format!("{list}; echo {END}\n");
    let mut lines = BufReader::new(&running.output).split(b'\n');
    while !shared.lock().stopped {
        shared.lock().wanted = false;
        out.write_all(command.as_bytes())?;
        out.flush()?;
        let mut names = BTreeMap::new();
        loop {
            let Some(line) = lines.next().transpose()? else { return Ok(()) };
            let line = String::from_utf8_lossy(&line);
            if line.starts_with(END) {
                break;
            }
            if let Some((pid, name)) = parse(&line) {
                names.insert(pid, name.to_owned());
            }
        }
        if !names.is_empty() {
            let changes = update(&mut shared.lock(), &names);
            changes.into_iter().for_each(&mut *on_change);
        }
        shared.update(|table| table.ready = true);
        let table = shared.wait(shared.lock(), MIN_INTERVAL, |table| table.stopped);
        drop(shared.wait(table, INTERVAL - MIN_INTERVAL, |table| table.stopped || table.wanted));
    }
    Ok(())
}

/// 新系统每行是进程号与名称，旧系统的进程号在第二列、名称在最后一列。表头与错误信息返回 `None`。
fn parse(line: &str) -> Option<(i32, &str)> {
    let parts: Vec<_> = line.split_whitespace().collect();
    let &[first, second, ..] = parts.as_slice() else { return None };
    let pid = if parts.len() == 2 { first.parse() } else { second.parse().or_else(|_| first.parse()) };
    Some((pid.ok()?, parts[parts.len() - 1]))
}

/// 依次返回结束的、开始的进程，以及是否有改名。
fn update(table: &mut Table, names: &BTreeMap<i32, String>) -> Vec<Change> {
    let mut renamed = std::mem::take(&mut table.renamed);
    let mut started = Vec::new();
    let mut ended = Vec::new();
    for (&pid, name) in names {
        let is_temporary = TEMPORARY.contains(&name.as_str());
        let known = table.processes.get(&pid).cloned();
        let old = known.as_ref().map(|proc| proc.names());
        // 名称已由日志得知，只是进程还没有改名，下次再看。
        if is_temporary && old.as_ref().is_some_and(|old| old.resolved) {
            continue;
        }
        let is_new = table.alive.insert(pid);
        if let Some(old) = old.as_ref().filter(|old| *old.process_name == **name) {
            if is_new && old.resolved {
                started.push(Change::Started { pid, application_id: old.application_id.clone() });
            }
            continue;
        }
        let new = Names::of_process(name, !is_temporary);
        if new.resolved {
            started.push(Change::Started { pid, application_id: new.application_id.clone() });
        }
        match (known, old) {
            (Some(proc), Some(old)) if !old.resolved => {
                proc.rename(new);
                renamed = true;
            }
            (_, old) => {
                // 不在运行的已经通知过了。
                if let Some(old) = old.filter(|_| !is_new) {
                    ended.push(Change::Ended { pid, application_id: old.application_id });
                }
                table.processes.insert(pid, Proc::new(pid, new));
            }
        }
    }
    let Table { processes, alive, .. } = table;
    for pid in alive.extract_if(.., |pid| !names.contains_key(pid)) {
        if let Some(proc) = processes.get(&pid) {
            ended.push(Change::Ended { pid, application_id: proc.names().application_id });
        }
    }
    // 已结束的进程仍可能有日志陆续到达，因此只在过多时清理。
    if processes.len() > alive.len() + MAX_DEAD {
        processes.retain(|pid, _| alive.contains(pid));
    }
    ended.append(&mut started);
    if renamed {
        ended.push(Change::Renamed);
    }
    ended
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_started_processes() {
        assert_eq!(started("Start proc 12:com.a:remote/u0a12 for service {com.a/.S}"), Some((12, "com.a:remote")));
        assert_eq!(started("Start proc com.a for activity com.a/.Main: pid=34 uid=10053 gids={}"), Some((34, "com.a")));
        assert_eq!(started("Start proc is slow"), None);
    }

    #[test]
    fn names_ended_processes() {
        let mut table = Table::default();
        let unknown = Proc::unknown(1);
        table.processes.insert(1, unknown.clone());
        table.name(1, "com.a");
        assert!(table.renamed && *unknown.names().application_id == *"com.a");
        // 进程号随后被其他进程使用，之前的消息不受影响。
        table.name(1, "com.b");
        assert_eq!((&*unknown.names().application_id, &*table.processes[&1].names().application_id), ("com.a", "com.b"));
        // 仍在运行的以 `ps` 为准。
        table.alive.insert(1);
        table.name(1, "com.c");
        assert_eq!(&*table.processes[&1].names().application_id, "com.b");
    }

    #[test]
    fn waits_for_names() {
        let poll = |table: &mut Table, name: &str| -> Vec<String> {
            let names = Some((1, name.to_owned())).filter(|(_, name)| !name.is_empty()).into_iter().collect();
            let describe = |change| match change {
                Change::Renamed => None,
                Change::Started { application_id, .. } => Some(format!("+{application_id}")),
                Change::Ended { application_id, .. } => Some(format!("-{application_id}")),
            };
            update(table, &names).into_iter().filter_map(describe).collect()
        };
        // 从日志得知名称之前与之后，`ps` 都可能只看到临时的名称。
        for polled_before in [false, true] {
            let mut table = Table::default();
            table.processes.insert(1, Proc::unknown(1));
            if polled_before {
                assert!(poll(&mut table, "usap64").is_empty());
            }
            table.name(1, "com.a");
            let proc = table.processes[&1].clone();
            assert!(poll(&mut table, "<pre-initialized>").is_empty());
            assert_eq!(poll(&mut table, "com.a"), ["+com.a"]);
            assert!(Arc::ptr_eq(&proc, &table.processes[&1]));
            assert_eq!(poll(&mut table, ""), ["-com.a"]);
            // 进程号由其他进程使用，之前的已经通知过。
            assert!(poll(&mut table, "zygote64").is_empty());
            assert_eq!(poll(&mut table, "com.b"), ["+com.b"]);
            // 两次查询之间结束并换成了别的进程。
            assert_eq!(poll(&mut table, "com.c"), ["-com.b", "+com.c"]);
        }
    }
}
