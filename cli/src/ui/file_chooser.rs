//! 选择文件：输入路径，或在列表中逐级进入目录。

use std::fs;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use crate::ui::popup::{Area, BOTTOM, ButtonLook, Popup, Response, SIDE, TOP, draw_button, draw_frame};
use crate::ui::screen::Screen;
use crate::ui::terminal::{Action, Key, KeyName, Mouse};
use crate::ui::text_field::TextField;
use crate::ui::theme::{self, Theme};
use crate::ui::width;
use crate::util::{absolute, file_name, home, regex};

const ROWS: i32 = 14;
/// 列表以外的行数：边框与标题、输入框、按钮及其间的空行。
const FRAME_ROWS: i32 = TOP + 2 + 2 + BOTTOM;

type OnChosen<A> = Box<dyn FnOnce(&mut A, PathBuf)>;

struct Entry {
    path: PathBuf,
    name: String,
    folder: bool,
}

pub struct FileChooser<A> {
    title: &'static str,
    saving: bool,
    /// 列出的文件的扩展名，含点、小写。保存时只列出目录。
    extensions: &'static [&'static str],
    on_chosen: Option<OnChosen<A>>,
    field: TextField,
    entries: Vec<Entry>,
    selected: Option<usize>,
    scroll: usize,
    area: Area,
}

impl<A: 'static> FileChooser<A> {
    /// 从 `folder` 开始选择已有的文件，只列出扩展名为 `extensions` 的。
    pub fn open(
        title: &'static str,
        folder: &Path,
        extensions: &'static [&'static str],
        on_chosen: impl FnOnce(&mut A, PathBuf) + 'static,
    ) -> Box<Self> {
        Self::new(title, false, extensions, with_slash(folder), Box::new(on_chosen))
    }

    /// 选择保存的位置，`file` 是建议的路径。
    pub fn save(title: &'static str, file: &Path, on_chosen: impl FnOnce(&mut A, PathBuf) + 'static) -> Box<Self> {
        Self::new(title, true, &[], file.to_string_lossy().into_owned(), Box::new(on_chosen))
    }

    fn new(title: &'static str, saving: bool, extensions: &'static [&'static str], text: String, on_chosen: OnChosen<A>) -> Box<Self> {
        let mut chooser = Self {
            title,
            saving,
            extensions,
            on_chosen: Some(on_chosen),
            field: TextField::new(text),
            entries: Vec::new(),
            selected: None,
            scroll: 0,
            area: Area::default(),
        };
        chooser.refresh();
        Box::new(chooser)
    }

    fn path(&self) -> PathBuf {
        let text = self.field.text();
        match text.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => home().join(rest.trim_start_matches('/')),
            _ => PathBuf::from(text),
        }
    }

    /// 输入的是目录而不是文件。
    fn is_folder_text(&self) -> bool {
        self.field.text().ends_with(['/', MAIN_SEPARATOR])
    }

    fn refresh(&mut self) {
        self.selected = None;
        self.scroll = 0;
        self.entries.clear();
        let path = self.path();
        let folder_text = self.is_folder_text();
        let folder = if folder_text { Some(path.as_path()) } else { path.parent().filter(|parent| !parent.as_os_str().is_empty()) };
        let Some(folder) = folder.filter(|folder| folder.is_dir()) else { return };
        // 保存时文件名是新的，不据此筛选目录。
        let prefix = if folder_text || self.saving { String::new() } else { file_name(&path).to_lowercase() };
        match fs::read_dir(folder) {
            Ok(files) => self.entries.extend(files.flatten().filter_map(|file| {
                let path = file.path();
                let name = file_name(&path);
                let folder = path.is_dir();
                accepts(&name.to_lowercase(), folder, &prefix, self.extensions).then_some(Entry { path, name, folder })
            })),
            Err(e) => crate::log::warn(format_args!("Failed to list {}", folder.display()), e),
        }
        self.entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
        if let Some(parent) = folder.parent() {
            self.entries.insert(0, Entry { path: parent.to_owned(), name: String::from(".."), folder: true });
        }
    }

    fn rows(&self) -> usize {
        (self.area.height - FRAME_ROWS).max(0) as usize
    }

    fn list_top(&self) -> i32 {
        self.area.y + TOP + 2
    }

    fn button_row(&self) -> i32 {
        self.area.y + self.area.height - BOTTOM - 1
    }

    fn ok_left(&self) -> i32 {
        self.area.x + self.area.width - SIDE - 20
    }

    fn set_text(&mut self, text: &str) {
        self.field.set(text);
        self.after_edit();
    }

    fn after_edit(&mut self) {
        if self.field.take_changed() {
            self.refresh();
        }
    }

    fn confirm(&mut self) -> Response<A> {
        if let Some(selected) = self.selected {
            return self.enter(selected);
        }
        if self.field.text().trim().is_empty() {
            return Response::default();
        }
        let path = self.path();
        if path.is_dir() {
            if !self.is_folder_text() {
                self.set_text(&with_slash(&path));
            }
        } else if self.saving || path.is_file() {
            return self.choose(&path);
        }
        Response::default()
    }

    fn enter(&mut self, index: usize) -> Response<A> {
        let entry = &self.entries[index];
        if !entry.folder {
            let path = entry.path.clone();
            return self.choose(&path);
        }
        let name = if self.saving && !self.is_folder_text() { file_name(&self.path()) } else { String::new() };
        let text = if name.is_empty() { with_slash(&entry.path) } else { entry.path.join(name).to_string_lossy().into_owned() };
        self.set_text(&text);
        Response::default()
    }

    fn choose(&mut self, path: &Path) -> Response<A> {
        let path = absolute(path);
        match self.on_chosen.take() {
            Some(on_chosen) => Response::close_and_run(move |app| on_chosen(app, path)),
            None => Response::close(),
        }
    }
}

fn with_slash(folder: &Path) -> String {
    let mut text = folder.to_string_lossy().into_owned();
    if !text.ends_with(MAIN_SEPARATOR) {
        text.push(MAIN_SEPARATOR);
    }
    text
}

/// `name` 与 `prefix` 都是小写。
fn accepts(name: &str, folder: bool, prefix: &str, extensions: &[&str]) -> bool {
    if !name.starts_with(prefix) || (name.starts_with('.') && !prefix.starts_with('.')) {
        return false;
    }
    folder || extensions.iter().any(|extension| name.ends_with(extension))
}

impl<A: 'static> Popup<A> for FileChooser<A> {
    fn layout(&mut self, screen: &Screen) {
        let width = screen.width.min(90);
        let height = screen.height.min(ROWS + FRAME_ROWS);
        self.area = Area { x: (screen.width - width) / 2, y: (screen.height - height) / 2, width, height };
    }

    fn area(&self) -> Area {
        self.area
    }

    fn draw(&mut self, screen: &mut Screen, theme: &Theme) {
        let left = self.area.x + SIDE;
        let width = self.area.width - 2 * SIDE;
        let top = self.area.y + TOP;
        draw_frame(screen, theme, self.area, Some(self.title));
        let back = screen.row_panel(left, top, width, theme::outlined(theme.field, theme.primary));
        self.field.draw(screen, theme, (left + 1, top, width - 2), true, back);
        if let Some(selected) = self.selected {
            self.scroll = self.scroll.min(selected).max((selected + 1).saturating_sub(self.rows()));
        }
        for (i, entry) in self.entries.iter().enumerate().skip(self.scroll).take(self.rows()) {
            let row = self.list_top() + (i - self.scroll) as i32;
            let back = if self.selected == Some(i) { screen.row_panel(left, row, width, theme.selected_row) } else { theme.popup };
            let text = format!("{}{}", entry.name, if entry.folder { "/" } else { "" });
            screen.put(left + 1, row, &width::fit(&text, width - 2), if entry.folder { theme.link } else { theme::DEFAULT }, back);
        }
        let ok = if self.saving { "Save" } else { "Open" };
        draw_button(screen, theme, self.ok_left(), self.button_row(), ok, ButtonLook { primary: true, ..ButtonLook::default() });
        draw_button(screen, theme, self.ok_left() + 10, self.button_row(), "Cancel", ButtonLook::default());
    }

    fn key(&mut self, key: &Key) -> Response<A> {
        match key.name {
            KeyName::Esc => return Response::close(),
            KeyName::Up => self.selected = self.selected.and_then(|selected| selected.checked_sub(1)),
            KeyName::Down => {
                let next = self.selected.map_or(0, |selected| selected + 1);
                self.selected = self.entries.len().checked_sub(1).map(|last| next.min(last));
            }
            KeyName::Enter => return self.confirm(),
            KeyName::Tab => {
                // 跳过指向上级目录的第一项。
                let first = usize::from(self.entries.len() > 1 && self.entries[0].name == "..");
                if self.selected.is_none() && !self.entries.is_empty() {
                    self.selected = Some(first);
                }
                if let Some(selected) = self.selected {
                    return self.enter(selected);
                }
            }
            _ => {
                self.field.key(key);
                self.after_edit();
            }
        }
        Response::default()
    }

    fn paste(&mut self, text: &str) {
        // 拖入终端的文件路径可能带引号或转义的空格。
        let text = text.trim();
        let quoted = regex!(r#"^(?:'(.*)'|"(.*)")$"#).captures(text).and_then(|found| found.get(1).or(found.get(2)));
        self.field.insert(&quoted.map_or(text, |inner| inner.as_str()).replace("\\ ", " "));
        self.after_edit();
    }

    fn mouse(&mut self, mouse: &Mouse) -> Response<A> {
        if mouse.action == Action::Wheel && mouse.button <= 1 {
            self.selected = None;
            let max = self.entries.len().saturating_sub(self.rows());
            self.scroll = self.scroll.saturating_add_signed(mouse.direction() as isize).min(max);
            return Response::default();
        }
        let row = mouse.y - self.list_top();
        let inside = mouse.x > self.area.x && mouse.x < self.area.x + self.area.width - 1;
        let index = Some(self.scroll + row.max(0) as usize)
            .filter(|index| inside && (0..self.rows() as i32).contains(&row) && *index < self.entries.len());
        if index.is_some() && mouse.action == Action::Move {
            self.selected = index;
        }
        if !mouse.is_press() || mouse.button != 0 {
            return Response::default();
        }
        let column = mouse.x - self.ok_left();
        if let Some(index) = index {
            return self.enter(index);
        } else if mouse.y == self.area.y + TOP {
            self.field.click(mouse.x - self.area.x - SIDE - 1, false);
        } else if mouse.y == self.button_row() && (0..8).contains(&column) {
            self.selected = None;
            return self.confirm();
        } else if mouse.y == self.button_row() && (10..20).contains(&column) {
            return Response::close();
        }
        Response::default()
    }
}
