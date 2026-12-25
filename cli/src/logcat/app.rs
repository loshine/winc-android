//! Logcat 窗口。[`App`] 只在界面线程中使用，其他线程通过 [`Poster`] 把操作交给它。

mod actions;
mod draw;
mod input;
mod menus;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::adb::{self, Adb};
use crate::device::{Device, Source};
use crate::device_tracker::{Change, DeviceTracker};
use crate::emulator::{self, Emulator};
use crate::gradle::summary;
use crate::logcat::MINE;
use crate::logcat::completion::Recent;
use crate::logcat::dialogs;
use crate::logcat::filter::Filter;
use crate::logcat::filter_parser::FilterParser;
use crate::logcat::format::Format;
use crate::logcat::log_view::LogView;
use crate::logcat::logcat_files;
use crate::logcat::message::Message;
use crate::logcat::opened;
use crate::logcat::popups::{Item, Menu, Popup, Response, Task};
use crate::logcat::session::Session;
use crate::logcat::state::State;
use crate::project::Project;
use crate::ui::console;
use crate::ui::icon::Icon;
use crate::ui::screen::Screen;
use crate::ui::terminal::Terminal;
use crate::ui::text_field::TextField;
use crate::ui::theme::{self, Color, Theme};
use crate::util::{length, now_millis, spawn};

const FRAME: Duration = Duration::from_millis(30);
const FILTER_DELAY: Duration = Duration::from_millis(100);
const REFRESH: Duration = Duration::from_secs(15);
const FALLBACK: Duration = Duration::from_millis(1500);

type PostedTask = Box<dyn FnOnce(&mut App) + Send>;

/// 可在任何线程中使用。
#[derive(Clone)]
pub struct Poster(Sender<PostedTask>);

impl Poster {
    /// 在界面线程中执行 `task`。
    pub fn post(&self, task: impl FnOnce(&mut App) + Send + 'static) {
        // 只有界面已经关闭时才会失败，此时不需要再执行。
        let _ = self.0.send(Box::new(task));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Filter,
    Log,
    Find,
}

/// 可以重复执行的操作。
type Command = Rc<dyn Fn(&mut App)>;

/// 可以单击的区域，每次绘制时重建。
#[derive(Clone)]
struct Hot {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    icon: Option<Icon>,
    tooltip: Option<String>,
    command: Command,
}

impl Hot {
    fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

#[derive(Clone)]
struct Notification {
    text: String,
    error: bool,
    links: Vec<(&'static str, Command)>,
}

/// 正在显示的弹窗。
struct Open {
    /// 打开它的按钮。
    anchor: Option<Icon>,
    popup: Box<Popup>,
}

/// 从旧到新排列的消息。
#[derive(Default)]
struct Backlog {
    messages: VecDeque<Arc<Message>>,
    size: usize,
}

impl Backlog {
    fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    fn extend(&mut self, messages: &[Arc<Message>]) {
        self.size += messages.iter().map(|message| length(&message.text)).sum::<usize>();
        self.messages.extend(messages.iter().cloned());
    }

    /// 移出超过 `limit` 的旧消息并返回，至少留下一条。
    fn trim(&mut self, limit: usize) -> Vec<Arc<Message>> {
        let mut removed = Vec::new();
        while self.size > limit
            && self.messages.len() > 1
            && let Some(message) = self.messages.pop_front()
        {
            self.size -= length(&message.text);
            removed.push(message);
        }
        removed
    }
}

#[derive(Default)]
struct Find {
    open: bool,
    field: TextField,
    match_case: bool,
    regex: bool,
    /// 上次查找时文档的版本。
    version: Option<u64>,
}

pub struct App {
    adb: Option<Adb>,
    emulator: Option<Emulator>,
    project: Arc<Project>,
    state: State,
    state_folder: PathBuf,
    terminal: Terminal,
    screen: Screen,
    /// 终端的颜色，编号见 [`theme`]。
    colors: [Color; theme::COUNT],
    /// 颜色变化后为 `None`，绘制时重新计算。
    theme: Option<Rc<Theme>>,
    poster: Poster,
    /// 按编号（即创建顺序）排列的定时操作。
    timers: BTreeMap<u64, (Instant, Task)>,
    last_id: u64,
    running: bool,

    parser: FilterParser,
    filter_field: TextField,
    filter: Option<Filter>,
    filter_timer: Option<u64>,
    /// 最近的消息，不论是否符合过滤条件。
    backlog: Backlog,
    /// 从 `backlog` 移出时符合过滤条件的消息。其他应用的日志很多时，用户正在看的不会因此消失。
    retained: Backlog,
    view: LogView,
    tags: Recent,
    packages: Recent,
    processes: Recent,

    devices: Vec<Device>,
    selected: Option<Device>,
    /// 正在启动的虚拟设备的名称，与这次启动的编号。
    starting: BTreeMap<String, u64>,
    /// 已启动过模拟器的次数，用来给每次启动编号。
    starts: u64,
    /// 正在由 Gradle 读取包名。
    syncing: bool,
    session: Option<Session>,
    /// 正在读取的设备。暂停后仍保留，设备断开或选择文件后为 `None`。
    connected: Option<Device>,
    /// 让运行应用的命令知道已经打开，见 [`opened`]。
    opened: Option<opened::Mark>,
    paused: bool,
    rename_pending: bool,

    focus: Focus,
    popups: Vec<Open>,
    hint_index: usize,
    hots: Vec<Hot>,
    filter_x: i32,
    filter_y: i32,
    filter_width: i32,
    mouse_x: i32,
    mouse_y: i32,
    tooltip: Option<String>,
    tooltip_timer: Option<u64>,
    notification: Option<Notification>,
    notification_timer: Option<u64>,
    last_interrupt: Option<Instant>,
    /// 日志中是否有堆栈，以及得出结果时文档的版本。
    frames: Option<(u64, bool)>,
    /// 最近一次查到的可以终止的包名。
    debuggable: Option<String>,
    find: Find,
}

/// 打开窗口，直到用户退出。
pub fn run(adb: Option<Adb>, emulator: Option<Emulator>, project: Project, state: State, state_folder: PathBuf) -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let poster = Poster(sender);
    let on_event = poster.clone();
    let terminal = Terminal::enter(move |event| on_event.post(move |app| app.handle(event)))?;
    App::new((adb, emulator), Arc::new(project), state, state_folder, terminal, poster).run(&receiver);
    Ok(())
}

impl App {
    fn new(
        (adb, emulator): (Option<Adb>, Option<Emulator>),
        project: Arc<Project>,
        state: State,
        state_folder: PathBuf,
        terminal: Terminal,
        poster: Poster,
    ) -> Self {
        let mut initial = match state.temporary_filter.as_ref().or(state.filter.as_ref()) {
            Some(filter) => filter.clone(),
            None if state.last_filter_is_default => state.last_filter.clone(),
            None => format!("{MINE} "),
        };
        if !project.is_android() && initial.contains(MINE) {
            initial.clear();
        }
        let parser = FilterParser::new(project.clone(), now_millis);
        let filter = parser.parse(&initial, state.match_case);
        let mut filter_field = TextField::new(initial);
        filter_field.placeholder = "Press ^Space to see suggestions";
        let mut find = Find::default();
        find.field.placeholder = "Search";
        Self {
            adb,
            emulator,
            view: LogView::new(project.clone()),
            project,
            state,
            state_folder,
            terminal,
            screen: Screen::default(),
            colors: [theme::DEFAULT; theme::COUNT],
            theme: None,
            poster,
            timers: BTreeMap::new(),
            last_id: 0,
            running: true,
            parser,
            filter_field,
            filter,
            filter_timer: None,
            backlog: Backlog::default(),
            retained: Backlog::default(),
            tags: Recent::default(),
            packages: Recent::default(),
            processes: Recent::default(),
            devices: Vec::new(),
            selected: None,
            starting: BTreeMap::new(),
            starts: 0,
            syncing: false,
            session: None,
            connected: None,
            opened: None,
            paused: false,
            rename_pending: false,
            focus: Focus::Log,
            popups: Vec::new(),
            hint_index: 0,
            hots: Vec::new(),
            filter_x: 0,
            filter_y: 0,
            filter_width: 0,
            mouse_x: -1,
            mouse_y: -1,
            tooltip: None,
            tooltip_timer: None,
            notification: None,
            notification_timer: None,
            last_interrupt: None,
            frames: None,
            debuggable: None,
            find,
        }
    }

    // ---- 主循环与定时 ----

    fn run(mut self, receiver: &Receiver<PostedTask>) {
        // 终端没有应答时按常见大小显示。
        self.later(Duration::from_millis(500), |app| {
            if app.screen.width == 0 {
                app.screen.resize(80, 24);
            }
        });
        self.start_background();
        let mut dirty = true;
        let mut next_frame = Instant::now();
        while self.running {
            let frame = (dirty && self.screen.width > 0).then_some(next_frame);
            let timer = self.timers.values().map(|(at, _)| *at).min();
            let action = match frame.into_iter().chain(timer).min() {
                Some(at) => receiver.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => receiver.recv().map_err(RecvTimeoutError::from),
            };
            // 出错的操作只影响自身，详情由 panic hook 记入日志。
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if let Ok(action) = action {
                    dirty = true;
                    action(&mut self);
                }
                dirty |= self.run_timers();
                self.after_edit();
            }));
            if dirty && self.screen.width > 0 && Instant::now() >= next_frame {
                dirty = false;
                let _ = catch_unwind(AssertUnwindSafe(|| self.draw()));
                next_frame = Instant::now() + FRAME;
            }
        }
        self.close();
    }

    fn start_background(&self) {
        let (terminal, poster) = (self.terminal.clone(), self.poster.clone());
        console::watch(move || terminal.query_size(), move || poster.post(|app| app.running = false));
        if let Some(adb) = self.adb.clone() {
            let poster = self.poster.clone();
            DeviceTracker::start(adb, move |change| {
                poster.post(|app| match change {
                    Change::Online(device) => app.online(device),
                    Change::Offline(serial) => app.offline(&serial),
                });
            });
        }
        let project = self.project.clone();
        self.background(move |poster| {
            project.index_sources();
            poster.post(|app| app.frames = None);
        });
        let (project, poster) = (self.project.clone(), self.poster.clone());
        spawn("refresh", move || {
            loop {
                std::thread::sleep(REFRESH);
                refresh_project(&project, &poster);
            }
        });
    }

    /// 恢复终端并保存状态。
    fn close(mut self) {
        self.terminal.leave();
        self.session = None;
        adb::stop_all();
        let filter = self.filter_field.text();
        if self.state.temporary_filter.as_deref() != Some(filter) {
            self.state.filter = Some(filter.to_owned());
        }
        self.state.save_project();
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// 经过 `delay` 后执行，返回的编号可用来取消。
    fn later(&mut self, delay: Duration, task: impl FnOnce(&mut Self) + 'static) -> u64 {
        let id = self.next_id();
        self.timers.insert(id, (Instant::now() + delay, Box::new(task)));
        id
    }

    fn cancel(&mut self, timer: Option<u64>) {
        if let Some(id) = timer {
            self.timers.remove(&id);
        }
    }

    /// 执行到时间的操作，返回是否执行过。
    fn run_timers(&mut self) -> bool {
        let now = Instant::now();
        let mut ran = false;
        while let Some(id) = self.timers.iter().find(|(_, (at, _))| *at <= now).map(|(id, _)| *id) {
            if let Some((_, task)) = self.timers.remove(&id) {
                ran = true;
                task(self);
            }
        }
        ran
    }

    /// 在后台线程中执行。
    fn background(&self, task: impl FnOnce(&Poster) + Send + 'static) {
        let poster = self.poster.clone();
        spawn("background", move || task(&poster));
    }

    /// 文本框的内容变化后更新过滤与查找。
    fn after_edit(&mut self) {
        if self.filter_field.take_changed() {
            self.cancel(self.filter_timer);
            self.filter_timer = Some(self.later(FILTER_DELAY, Self::apply_filter));
        }
        if self.find.field.take_changed() {
            self.search();
        }
    }

    // ---- 弹窗 ----

    fn open(&mut self, popup: Box<Popup>) {
        self.popups.push(Open { anchor: None, popup });
    }

    /// 显示由 `anchor` 按钮打开的弹窗。
    fn open_from(&mut self, anchor: Icon, popup: Box<Popup>) {
        self.popups.push(Open { anchor: Some(anchor), popup });
    }

    /// 处理最上层弹窗的结果。
    fn respond(&mut self, response: Response) {
        if response.close {
            self.popups.pop();
        }
        if let Some(task) = response.task {
            task(self);
        }
    }

    /// 补全列表的位置。
    fn completion(&mut self) -> Option<usize> {
        self.popups.iter_mut().position(|open| open.popup.as_menu().is_some_and(|menu| menu.completion))
    }

    fn close_completion(&mut self) {
        if let Some(index) = self.completion() {
            self.popups.remove(index);
        }
    }

    /// 仍在显示的菜单项，后台任务完成后用来更新它。
    fn item_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.popups
            .iter_mut()
            .filter_map(|open| open.popup.as_menu())
            .flat_map(|menu: &mut Menu| &mut menu.items)
            .find(|item| item.id == id)
    }

    // ---- 项目 ----

    fn sync_project(&mut self) {
        self.syncing = true;
        let project = self.project.clone();
        self.background(move |poster| {
            let result = project.sync();
            refresh_project(&project, poster);
            poster.post(move |app| {
                app.syncing = false;
                if let Err(message) = result {
                    let reason = summary(&message);
                    app.notify(format!("{reason}\nRun “Sync Project with Gradle Files” to see the full output."), true, Vec::new());
                }
            });
        });
    }

    // ---- 设备 ----

    fn is_selected(&self, device: &Device) -> bool {
        self.selected.as_ref().is_some_and(|selected| selected.is_same(device))
    }

    fn online(&mut self, device: Device) {
        if let Some(avd) = &device.avd {
            self.starting.remove(avd);
        }
        match self.devices.iter_mut().find(|other| other.is_same(&device)) {
            Some(known) => *known = device.clone(),
            None => self.devices.push(device.clone()),
        }
        if self.is_selected(&device) {
            self.select(device);
        } else if self.selected.is_none() {
            // 优先等待上次使用的设备。
            if self.state.device.as_deref().is_none_or(|id| device.has_id(id)) {
                self.select(device);
            } else {
                self.later(FALLBACK, Self::select_first);
            }
        }
    }

    fn select_first(&mut self) {
        if self.selected.is_none()
            && let Some(device) = self.devices.iter().find(|device| device.online).cloned()
        {
            self.select(device);
        }
    }

    fn offline(&mut self, serial: &str) {
        let Some(device) = self.devices.iter_mut().find(|device| device.online && device.serial() == Some(serial)) else { return };
        device.online = false;
        let device = device.clone();
        if self.is_selected(&device) {
            self.selected = Some(device);
            self.session = None;
            self.connected = None;
            self.paused = false;
        }
    }

    fn select(&mut self, device: Device) {
        let same = self.is_selected(&device);
        self.selected = Some(device.clone());
        self.session = None;
        self.paused = false;
        self.connected = None;
        if !same {
            self.clear_messages();
        }
        self.opened = None;
        if device.is_file() {
            self.load_file(device, true);
            return;
        }
        if let Some(id) = device.id() {
            let mark = opened::mark(&self.state_folder, &self.project.root, &id, self.project.fixed_ids().as_deref());
            self.opened = mark.inspect_err(|e| crate::log::warn("Failed to mark the opened device", e)).ok();
        }
        self.state.device = device.id();
        self.state.save_project();
        if device.online {
            self.start(device);
        }
    }

    fn start(&mut self, device: Device) {
        self.session = None;
        self.clear_messages();
        self.paused = false;
        if let Some(adb) = &self.adb {
            self.session = Session::start(adb, &device, self.project.clone(), self.poster.clone());
        }
        self.connected = Some(device);
    }

    /// 未启动的模拟器：已创建而不在设备列表中的，不含已断开的。
    fn stopped_emulators(&self) -> Vec<Device> {
        if self.adb.is_none() || self.emulator.is_none() {
            return Vec::new();
        }
        let avds = emulator::avds().into_iter().map(Device::of_avd);
        avds.filter(|device| !self.devices.iter().any(|other| other.avd == device.avd)).collect()
    }

    fn is_starting(&self, device: &Device) -> bool {
        !device.online && device.avd.as_ref().is_some_and(|avd| self.starting.contains_key(avd))
    }

    /// 选中未运行的模拟器并启动它，连接后自动开始读取。
    fn start_emulator(&mut self, device: Device) {
        let (Some(emulator), Some(avd)) = (self.emulator.clone(), device.avd.clone()) else { return };
        // 菜单打开期间可能已经由别处启动并连接。
        if let Some(online) = self.devices.iter().find(|other| other.online && other.avd == device.avd).cloned() {
            if !self.is_selected(&online) {
                self.select(online);
            }
            return;
        }
        if !self.devices.iter().any(|other| other.is_same(&device)) {
            self.devices.push(device.clone());
        }
        self.select(device.clone());
        if self.starting.contains_key(&avd) {
            return;
        }
        self.starts += 1;
        let start = self.starts;
        self.starting.insert(avd.clone(), start);
        let (poster, started) = (self.poster.clone(), device.clone());
        let on_exit = move |reason| poster.post(move |app| app.emulator_exited(&started, start, reason));
        if let Err(e) = emulator.start(&avd, on_exit) {
            self.emulator_exited(&device, start, Some(e.to_string()));
        }
    }

    /// 连接之后的退出由设备的断开体现，这里只处理没有启动成功的。`start` 是那次启动的编号，之前启动的可能这时才退出。
    fn emulator_exited(&mut self, device: &Device, start: u64, reason: Option<String>) {
        let Some(avd) = device.avd.as_ref().filter(|avd| self.starting.get(*avd) == Some(&start)) else { return };
        self.starting.remove(avd);
        if device.source == Source::Avd {
            self.remove_device(device);
        }
        if let Some(reason) = reason {
            self.notify(format!("Failed to start {} - {reason}", device.name), true, Vec::new());
        }
    }

    fn remove_device(&mut self, device: &Device) {
        self.devices.retain(|other| !other.is_same(device));
        if self.is_selected(device) {
            self.session = None;
            self.selected = None;
            self.connected = None;
            self.clear_messages();
            self.select_first();
        }
    }

    fn open_file(&mut self, file: &Path) {
        let device = Device::of_file(file);
        if !self.devices.iter().any(|other| other.is_same(&device)) {
            self.devices.push(device.clone());
        }
        self.select(device);
    }

    /// `use_filter` 表示同时恢复保存时的过滤条件。
    fn load_file(&self, device: Device, use_filter: bool) {
        self.background(move |poster| {
            let Some(file) = device.file() else { return };
            match logcat_files::read(file) {
                Ok(content) => poster.post(move |app| {
                    if !app.is_selected(&device) {
                        return;
                    }
                    app.clear_messages();
                    let filter = if use_filter { content.filter_for(&app.project.application_ids()) } else { None };
                    if let Some(filter) = filter {
                        app.filter_field.set(&filter);
                        app.apply_filter();
                    }
                    app.on_messages(content.messages);
                }),
                Err(e) => {
                    crate::log::warn(format_args!("Failed to load {}", file.display()), &e);
                    let message = format!("Failed to load Logcat from file \"{}\"\n{e}\n\nRemove from list?", file.display());
                    poster.post(move |app| {
                        app.open(dialogs::confirm("Logcat Selection Error", &message, move |app| app.remove_device(&device)));
                    });
                }
            }
        });
    }

    // ---- 消息 ----

    fn clear_messages(&mut self) {
        self.backlog = Backlog::default();
        self.retained = Backlog::default();
        self.view.clear();
    }

    /// 收到新的消息。
    pub fn on_messages(&mut self, messages: Vec<Arc<Message>>) {
        for message in &messages {
            let names = message.proc.names();
            self.tags.remember(&message.tag);
            self.packages.remember(&names.application_id);
            self.processes.remember(&names.process_name);
        }
        self.backlog.extend(&messages);
        self.trim_backlog();
        let shown = visible(&mut self.filter, &self.state, &messages);
        self.append(&shown);
    }

    fn trim_backlog(&mut self) {
        let removed = self.backlog.trim(self.state.buffer_size);
        if self.filter.is_some() {
            let removed = visible(&mut self.filter, &self.state, &removed);
            self.retained.extend(&removed);
        }
        self.retained.trim(self.state.buffer_size);
    }

    /// 所有保留的消息，从旧到新。
    fn messages(&self) -> Vec<Arc<Message>> {
        self.retained.messages.iter().chain(&self.backlog.messages).cloned().collect()
    }

    fn append(&mut self, messages: &[Arc<Message>]) {
        let format = if self.state.compact_view { &self.state.compact } else { &self.state.standard };
        self.view.document.foldings.clone_from(&self.state.foldings);
        self.view.append(messages, format, self.state.soft_wrap, self.state.buffer_size);
    }

    fn show_backlog(&mut self) {
        let messages = self.messages();
        let shown = visible(&mut self.filter, &self.state, &messages);
        self.append(&shown);
    }

    fn reload(&mut self) {
        self.view.clear();
        self.show_backlog();
    }

    /// 重新生成内容，光标与滚动位置留在原处。
    fn reload_in_place(&mut self) {
        let anchor = self.view.start_reload();
        self.show_backlog();
        self.view.finish_reload(&anchor);
    }

    /// 已有消息的进程查到了名称。
    pub fn on_renamed(&mut self) {
        if self.rename_pending {
            return;
        }
        self.rename_pending = true;
        self.later(Duration::from_millis(200), |app| {
            app.rename_pending = false;
            app.reload_in_place();
        });
    }

    // ---- 过滤 ----

    fn apply_filter(&mut self) {
        self.cancel(self.filter_timer);
        self.filter_field.take_changed();
        self.filter = self.parser.parse(self.filter_field.text(), self.state.match_case);
        self.reload();
    }

    fn add_to_history(&mut self) {
        let text = self.filter_field.text();
        let is_named = self.parser.parse(text, self.state.match_case).is_some_and(|filter| filter.name().is_some());
        self.state.add_history(text, is_named);
    }

    /// 加入或去掉 `term` 后的过滤条件，不合语法时返回 `None`。
    fn toggled(&self, term: &str) -> Option<String> {
        let filter = self.filter_field.text();
        let next = if filter.contains(term) {
            let pattern = format!("(?<![A-Za-z0-9_-]){}(?![A-Za-z0-9_.])", fancy_regex::escape(term));
            let without = fancy_regex::Regex::new(&pattern).ok()?.replace_all(filter, " ").into_owned();
            crate::util::regex!(" {2,}").replace_all(&without, " ").trim().to_owned()
        } else if filter.is_empty() {
            term.to_owned()
        } else {
            format!("{} {term}", filter.trim_end())
        };
        self.parser.is_valid(&next).then_some(next)
    }

    fn toggle_filter(&mut self, term: &str) {
        if let Some(next) = self.toggled(term) {
            self.filter_field.set(&next);
        }
    }

    // ---- 对话框的结果 ----

    pub fn apply_formats(&mut self, standard: Format, compact: Format, compact_by_default: bool) {
        self.state.update_shared(|state| {
            state.standard = standard;
            state.compact = compact;
            state.compact_by_default = compact_by_default;
        });
        self.reload();
    }

    pub fn apply_settings(&mut self, edit: impl FnOnce(&mut State)) {
        self.state.update_shared(edit);
        self.trim_backlog();
        self.reload();
    }

    pub fn apply_foldings(&mut self, foldings: Vec<String>) {
        self.state.update_shared(|state| state.foldings = foldings);
        self.view.document.foldings.clone_from(&self.state.foldings);
        self.view.document.refold();
    }
}

/// 重新读取项目，包名有变化时更新过滤结果。
fn refresh_project(project: &Project, poster: &Poster) {
    if project.refresh() {
        poster.post(|app| {
            if app.filter_field.text().contains(MINE) {
                app.apply_filter();
            }
        });
    }
}

/// 应当显示的消息：未被忽略且符合过滤条件，或是系统消息。
fn visible<'a>(filter: &mut Option<Filter>, state: &State, messages: impl IntoIterator<Item = &'a Arc<Message>>) -> Vec<Arc<Message>> {
    if let Some(filter) = filter {
        filter.prepare();
    }
    let ignored = Ignored::of(state);
    let shows = |message: &Message| !ignored.contains(message) && filter.as_ref().is_none_or(|filter| filter.matches(message));
    messages.into_iter().filter(|message| message.is_system() || shows(message)).cloned().collect()
}

/// 用户选择忽略的标签与应用。
struct Ignored<'a> {
    tags: &'a BTreeSet<String>,
    apps: &'a BTreeSet<String>,
}

impl<'a> Ignored<'a> {
    fn of(state: &'a State) -> Self {
        Self { tags: &state.ignored_tags, apps: &state.ignored_apps }
    }

    fn contains(&self, message: &Message) -> bool {
        self.tags.contains(&message.tag)
            || (!self.apps.is_empty() && self.apps.contains(&*message.proc.names().application_id))
            || message.tag.starts_with("studio.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_backlog() {
        let mut backlog = Backlog::default();
        backlog.extend(&["aaaa", "bbb", "cc"].map(|text| Message::system(text.to_owned())));
        let texts = |messages: Vec<Arc<Message>>| messages.iter().map(|message| message.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(backlog.trim(5)), ["aaaa"]);
        assert_eq!((texts(backlog.trim(0)), backlog.size), (vec![String::from("bbb")], 2));
    }
}
