//! 终端输入的解码与模式切换。

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;

use crate::ui::console;
use crate::ui::images;
use crate::ui::theme::{self, Color};
use crate::util::{round, spawn};

pub const SHIFT: u8 = 1;
pub const ALT: u8 = 2;
pub const CTRL: u8 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyName {
    /// 可打印字符，或与 Ctrl、Alt 组合的字符。
    Char(char),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Tab,
    Esc,
    Backspace,
    Delete,
    F3,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub name: KeyName,
    pub modifiers: u8,
}

impl Key {
    /// 是否是只按着 Ctrl 的该字符。
    pub fn is_ctrl(&self, letter: char) -> bool {
        self.name == KeyName::Char(letter) && self.modifiers == CTRL
    }

    pub fn is_alt(&self, letter: char) -> bool {
        self.name == KeyName::Char(letter) && self.modifiers & ALT != 0
    }

    pub fn shift(&self) -> bool {
        self.modifiers & SHIFT != 0
    }

    pub fn ctrl(&self) -> bool {
        self.modifiers & CTRL != 0
    }

    pub fn alt(&self) -> bool {
        self.modifiers & ALT != 0
    }

    /// 直接输入的字符。
    pub fn typed(&self) -> Option<char> {
        match self.name {
            KeyName::Char(c) if c >= ' ' && c != '\u{7F}' && self.modifiers & (CTRL | ALT) == 0 => Some(c),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Press,
    Release,
    Drag,
    Move,
    Wheel,
}

/// 鼠标。`button` 为 0 左、1 中、2 右；滚轮为 0 上、1 下、2 左、3 右。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mouse {
    pub action: Action,
    pub button: u8,
    pub x: i32,
    pub y: i32,
    pub modifiers: u8,
}

impl Mouse {
    pub fn is_press(&self) -> bool {
        self.action == Action::Press
    }

    /// 向上或向左滚动时为 -1，否则为 1。
    pub fn direction(&self) -> i32 {
        if self.button.is_multiple_of(2) { -1 } else { 1 }
    }

    /// 滚轮是否用来横向滚动。
    pub fn is_horizontal(&self) -> bool {
        self.button >= 2 || self.modifiers & SHIFT != 0
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    Key(Key),
    Mouse(Mouse),
    Paste(String),
    Size {
        columns: i32,
        rows: i32,
    },
    /// 终端的一种颜色，编号见 [`theme`]。
    Color {
        index: usize,
        color: Color,
    },
    /// 终端换了主题，需要重新询问颜色。
    ColorsChanged,
    /// 单元格的像素大小。
    Cell {
        width: i32,
        height: i32,
    },
    /// 终端可以显示图片。
    ImagesSupported,
    FocusGained,
    /// 终端已关闭。
    Closed,
}

const ENTER: &str = "\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[?2031h\x1b[?7l";
const LEAVE: &str = "\x1b[0m\x1b[?7h\x1b[?2031l\x1b[?2004l\x1b[?1004l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?25h\x1b[?1049l";
/// ESC 之后这么久没有后续字节，视为单独按下 Esc。
const ESCAPE: Duration = Duration::from_millis(40);
const MAX_PASTE: usize = 1 << 20;

/// 可在任何线程中使用。
#[derive(Clone)]
pub struct Terminal {
    /// 进入时保存的模式，离开后为 `None`。
    saved: Arc<Mutex<Option<console::Mode>>>,
}

impl Terminal {
    /// 切换到原始模式与备用屏幕，开始读取输入。不在终端中时返回错误。
    pub fn enter(on_event: impl FnMut(Event) + Send + 'static) -> io::Result<Self> {
        let terminal = Self { saved: Arc::new(Mutex::new(Some(console::enter_raw_mode()?))) };
        terminal.write(ENTER);
        terminal.write(images::QUERY);
        terminal.query_colors();
        // 大小最后询问：收到应答后开始绘制，此时颜色等已经知道。
        terminal.query_size();
        let (sender, receiver) = mpsc::channel();
        spawn("input", move || {
            let mut buffer = [0; 4096];
            loop {
                match console::read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        if sender.send(buffer[..count].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        crate::log::warn("Terminal input closed", e);
                        break;
                    }
                }
            }
        });
        spawn("decoder", move || Decoder { input: Input::new(receiver), on_event }.run());
        Ok(terminal)
    }

    /// 恢复终端，之后不再输出。
    pub fn leave(&self) {
        let mut saved = self.saved.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mode) = saved.take() {
            send(images::CLEAR);
            send(LEAVE);
            console::restore(&mode);
        }
    }

    pub fn write(&self, text: &str) {
        if self.saved.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            send(text);
        }
    }

    pub fn query_colors(&self) {
        let mut text = String::from("\x1b]10;?\x1b\\\x1b]11;?\x1b\\");
        for i in 0..16 {
            text.push_str(&format!("\x1b]4;{i};?\x1b\\"));
        }
        self.write(&text);
    }

    /// 把光标移到最远处再询问位置，即可得到大小，不依赖系统接口。
    pub fn query_size(&self) {
        self.write("\x1b[16t\x1b7\x1b[9999;9999H\x1b[6n\x1b8");
    }

    pub fn copy(&self, text: &str) {
        self.write(&format!("\x1b]52;c;{}\x1b\\", BASE64_STANDARD.encode(text)));
    }
}

/// 写到标准输出并立即显示。
pub fn send(text: &str) {
    let mut out = io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        crate::log::warn("Terminal closed", e);
    }
}

/// 逐字节读取，可以限时等待。
struct Input {
    receiver: Receiver<Vec<u8>>,
    buffer: std::vec::IntoIter<u8>,
}

impl Input {
    fn new(receiver: Receiver<Vec<u8>>) -> Self {
        Self { receiver, buffer: Vec::new().into_iter() }
    }

    /// 等待下一个字节，输入结束时返回 `None`。
    fn wait(&mut self) -> Option<u8> {
        loop {
            if let Some(byte) = self.buffer.next() {
                return Some(byte);
            }
            match self.receiver.recv() {
                Ok(bytes) => self.buffer = bytes.into_iter(),
                Err(_) => return None,
            }
        }
    }

    /// 限时等待下一个字节，超时或输入结束时返回 `None`。
    fn next(&mut self, timeout: Duration) -> Option<u8> {
        loop {
            if let Some(byte) = self.buffer.next() {
                return Some(byte);
            }
            match self.receiver.recv_timeout(timeout) {
                Ok(bytes) => self.buffer = bytes.into_iter(),
                Err(_) => return None,
            }
        }
    }
}

struct Decoder<F> {
    input: Input,
    on_event: F,
}

impl<F: FnMut(Event)> Decoder<F> {
    fn run(mut self) {
        while let Some(byte) = self.input.wait() {
            if byte == 0x1B {
                self.escape();
            } else {
                self.key(byte, 0);
            }
        }
        (self.on_event)(Event::Closed);
    }

    fn named(&mut self, name: KeyName, modifiers: u8) {
        (self.on_event)(Event::Key(Key { name, modifiers }));
    }

    fn key(&mut self, byte: u8, modifiers: u8) {
        match byte {
            0x00 => self.named(KeyName::Char(' '), modifiers | CTRL),
            0x08 => self.named(KeyName::Backspace, modifiers | CTRL),
            0x7F => self.named(KeyName::Backspace, modifiers),
            0x09 => self.named(KeyName::Tab, modifiers),
            0x0A | 0x0D => self.named(KeyName::Enter, modifiers),
            1..0x1B => self.named(KeyName::Char(char::from(b'a' + byte - 1)), modifiers | CTRL),
            0x20.. => {
                let c = self.character(byte);
                self.named(KeyName::Char(c), modifiers);
            }
            _ => {}
        }
    }

    fn character(&mut self, first: u8) -> char {
        let count = match first {
            0..0x80 => return char::from(first),
            0xF0.. => 4,
            0xE0.. => 3,
            _ => 2,
        };
        let mut utf8 = vec![first];
        while utf8.len() < count {
            match self.input.next(ESCAPE) {
                Some(byte) => utf8.push(byte),
                None => return char::REPLACEMENT_CHARACTER,
            }
        }
        String::from_utf8_lossy(&utf8).chars().next().unwrap_or(char::REPLACEMENT_CHARACTER)
    }

    fn escape(&mut self) {
        match self.input.next(ESCAPE) {
            None => self.named(KeyName::Esc, 0),
            Some(b'[') => self.control(),
            Some(b'O') => {
                if let Some(byte) = self.input.next(ESCAPE) {
                    self.function(byte, 0);
                }
            }
            Some(b']') => {
                let reply = self.string();
                self.color(&reply);
            }
            Some(b'_') => {
                if self.string() == "Gi=1;OK" {
                    (self.on_event)(Event::ImagesSupported);
                }
            }
            Some(0x1B) => {
                self.named(KeyName::Esc, 0);
                self.escape();
            }
            Some(byte) => self.key(byte, ALT),
        }
    }

    /// CSI 序列。
    fn control(&mut self) {
        let mut args = String::new();
        let last = loop {
            match self.input.next(ESCAPE) {
                None => return,
                Some(byte @ 0x40..=0x7E) => break byte,
                Some(byte) => args.push(char::from(byte)),
            }
        };
        if let Some(mouse) = args.strip_prefix('<') {
            if let Some(mouse) = parse_mouse(mouse, last == b'm') {
                (self.on_event)(Event::Mouse(mouse));
            }
            return;
        }
        if args.starts_with("?997;") {
            (self.on_event)(Event::ColorsChanged);
            return;
        }
        let number = |index, fallback| args.split(';').nth(index).and_then(|part| part.parse::<i32>().ok()).unwrap_or(fallback);
        let first = number(0, 1);
        let modifiers = ((number(1, 1) - 1).max(0) & 7) as u8;
        match last {
            b'R' => (self.on_event)(Event::Size { columns: number(1, 80), rows: first }),
            b't' if first == 6 => (self.on_event)(Event::Cell { width: number(2, 0), height: number(1, 0) }),
            b't' | b'O' => {}
            b'I' => (self.on_event)(Event::FocusGained),
            b'Z' => self.named(KeyName::Tab, SHIFT),
            b'~' => match first {
                200 => self.paste(),
                1 | 7 => self.named(KeyName::Home, modifiers),
                4 | 8 => self.named(KeyName::End, modifiers),
                3 => self.named(KeyName::Delete, modifiers),
                5 => self.named(KeyName::PageUp, modifiers),
                6 => self.named(KeyName::PageDown, modifiers),
                13 => self.named(KeyName::F3, modifiers),
                _ => {}
            },
            _ => self.function(last, modifiers),
        }
    }

    fn function(&mut self, byte: u8, modifiers: u8) {
        let name = match byte {
            b'A' => KeyName::Up,
            b'B' => KeyName::Down,
            b'C' => KeyName::Right,
            b'D' => KeyName::Left,
            b'H' => KeyName::Home,
            b'F' => KeyName::End,
            b'R' => KeyName::F3,
            b'M' => KeyName::Enter,
            _ => return,
        };
        self.named(name, modifiers);
    }

    fn paste(&mut self) {
        const END: &[u8] = b"\x1b[201~";
        let mut text = Vec::new();
        let mut matched = 0;
        while matched < END.len() {
            let Some(byte) = self.input.next(Duration::from_secs(2)) else { break };
            if byte == END[matched] {
                matched += 1;
                continue;
            }
            text.extend_from_slice(&END[..matched]);
            matched = usize::from(byte == END[0]);
            if matched == 0 && text.len() < MAX_PASTE {
                text.push(byte);
            }
        }
        (self.on_event)(Event::Paste(String::from_utf8_lossy(&text).into_owned()));
    }

    /// 读取 OSC 或 APC 序列的内容，直到结束符。
    fn string(&mut self) -> String {
        let mut text = String::new();
        while let Some(byte) = self.input.next(Duration::from_millis(500)) {
            match byte {
                0x07 => break,
                0x1B => {
                    self.input.next(ESCAPE);
                    break;
                }
                _ if text.len() < 1000 => text.push(char::from(byte)),
                _ => {}
            }
        }
        text
    }

    /// 颜色的应答，如 `11;rgb:1e1e/1f1f/2222` 或 `4;1;rgb:…`。
    fn color(&mut self, reply: &str) {
        if let Some((index, color)) = parse_color(reply) {
            (self.on_event)(Event::Color { index, color });
        }
    }
}

fn parse_color(reply: &str) -> Option<(usize, Color)> {
    let (which, value) = reply.split_once(";rgb:")?;
    let index = match which {
        "10" => theme::FOREGROUND,
        "11" => theme::BACKGROUND,
        _ => which.strip_prefix("4;")?.parse().ok()?,
    };
    let parts: Vec<_> = value.split('/').collect();
    if index >= theme::COUNT || parts.len() != 3 {
        return None;
    }
    let mut color = 0;
    for part in parts {
        let channel = f64::from(u16::from_str_radix(part, 16).ok()?);
        color = color << 8 | round(channel * 255.0 / (16f64.powi(part.len() as i32) - 1.0));
    }
    Some((index, color))
}

fn parse_mouse(args: &str, release: bool) -> Option<Mouse> {
    let numbers: Vec<i32> = args.split(';').filter_map(|part| part.parse().ok()).collect();
    let &[code, x, y] = numbers.as_slice() else { return None };
    let action = if code & 64 != 0 {
        Action::Wheel
    } else if release {
        Action::Release
    } else if code & 32 == 0 {
        Action::Press
    } else if code & 3 == 3 {
        Action::Move
    } else {
        Action::Drag
    };
    let flag = |bit, modifier| if code & bit != 0 { modifier } else { 0 };
    let modifiers = flag(4, SHIFT) | flag(8, ALT) | flag(16, CTRL);
    Some(Mouse { action, button: (code & 3) as u8, x: x - 1, y: y - 1, modifiers })
}
