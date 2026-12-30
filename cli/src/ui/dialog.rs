//! 对话框，由固定位置的控件组成。

use crate::ui::popup::{Area, BOTTOM, ButtonLook, Popup, Response, SIDE, TOP, draw_button, draw_frame, draw_sides};
use crate::ui::screen::{self, Screen};
use crate::ui::terminal::{Action, Key, KeyName, Mouse};
use crate::ui::text_field::TextField;
use crate::ui::theme::{self, Theme};
use crate::ui::width;

type Get<M, T> = Box<dyn Fn(&M) -> T>;
type Set<M, T> = Box<dyn Fn(&mut M, T)>;
type OnClick<M, A> = Box<dyn Fn(&mut M) -> Response<A>>;

enum Control<M, A> {
    Label {
        text: &'static str,
        heading: bool,
    },
    Check {
        label: &'static str,
        get: Get<M, bool>,
        set: Set<M, bool>,
    },
    /// 在几个选项中切换。
    Choice {
        options: &'static [&'static str],
        get: Get<M, usize>,
        set: Set<M, usize>,
    },
    Field(Box<dyn Fn(&mut M) -> &mut TextField>),
    /// 整数输入框，上下键或点击两侧箭头调整。输入过程中的文字可以暂时超出范围，离开时才修正。
    Number {
        min: usize,
        max: usize,
        get: Get<M, usize>,
        set: Set<M, usize>,
        typed: Option<String>,
    },
    Button {
        label: &'static str,
        action: OnClick<M, A>,
        default: bool,
    },
    /// 像链接一样的按钮。
    Link {
        label: &'static str,
        action: Box<dyn Fn(&mut M)>,
    },
    /// 自行绘制的区域，不接受输入。
    Paint(Painter<M>),
}

type Painter<M> = Box<dyn Fn(&M, &mut Screen, &Theme, i32, i32)>;

/// 控件，坐标相对于对话框内容区左上角。
pub struct Widget<M, A> {
    left: i32,
    top: i32,
    span: i32,
    enabled: Get<M, bool>,
    control: Control<M, A>,
}

impl<M, A> Widget<M, A> {
    /// 只在条件成立时启用。
    pub fn when(&mut self, condition: impl Fn(&M) -> bool + 'static) {
        self.enabled = Box::new(condition);
    }

    fn focusable(&self, model: &M) -> bool {
        !matches!(self.control, Control::Label { .. } | Control::Paint(_)) && (self.enabled)(model)
    }

    fn draw(&mut self, model: &mut M, screen: &mut Screen, theme: &Theme, (x, y): (i32, i32), focused: bool) {
        let on = (self.enabled)(model);
        let fore = if on { theme::DEFAULT } else { theme.muted };
        let outline = if focused { theme.primary } else { theme.border };
        match &mut self.control {
            Control::Label { text, heading } => {
                screen.put_styled(x, y, text, fore, theme.popup, if *heading { screen::BOLD } else { 0 });
            }
            Control::Check { label, get, .. } => {
                let checked = get(model);
                let back = if focused { theme.selected } else { theme.popup };
                let mark = if checked { "[✓]" } else { "[ ]" };
                let end = screen.put(x, y, mark, if on && checked { theme.link } else { fore }, back);
                screen.put(end, y, &format!(" {label}"), fore, back);
            }
            Control::Choice { options, get, .. } => {
                let current = get(model);
                let mut column = x;
                for (i, option) in options.iter().enumerate() {
                    let (fill, fore) = match (i == current, focused) {
                        (true, true) => (theme.primary, if on { theme.primary_text } else { fore }),
                        (true, false) => (theme.selected, fore),
                        (false, _) => (theme.field, fore),
                    };
                    let text = format!(" {option} ");
                    let back = screen.row_panel(column, y, width::of(&text), theme::solid(fill));
                    column = screen.put(column, y, &text, fore, back) + 1;
                }
            }
            Control::Field(field) => {
                let back = screen.row_panel(x, y, self.span, theme::outlined(theme.field, outline));
                field(model).draw(screen, theme, (x + 1, y, self.span - 2), focused, back);
            }
            Control::Number { get, typed, .. } => {
                if !focused {
                    *typed = None;
                }
                let fill = if focused { theme.selected } else { theme.field };
                let back = screen.row_panel(x, y, self.span, theme::outlined(fill, outline));
                let text = typed.clone().unwrap_or_else(|| get(model).to_string());
                screen.put(x, y, &format!(" - {text:>3} + "), fore, back);
            }
            Control::Button { label, default, .. } => {
                draw_button(screen, theme, x, y, label, ButtonLook { disabled: !on, primary: on && *default, focused });
            }
            Control::Link { label, .. } => {
                let back = if focused { theme.selected } else { theme.popup };
                screen.put_styled(x, y, label, theme.link, back, screen::UNDERLINE);
            }
            Control::Paint(painter) => painter(model, screen, theme, x, y),
        }
    }

    /// 处理按键，未使用时返回 `None`。
    fn key(&mut self, model: &mut M, key: &Key) -> Option<Response<A>> {
        let space = key.typed() == Some(' ');
        match &mut self.control {
            Control::Check { .. } if space => return Some(self.click(model, 0)),
            Control::Button { .. } | Control::Link { .. } if space || key.name == KeyName::Enter => return Some(self.click(model, 0)),
            Control::Choice { options, get, set } => {
                let by = match key.name {
                    KeyName::Left => options.len() - 1,
                    KeyName::Right => 1,
                    _ if space => 1,
                    _ => return None,
                };
                let next = (get(model) + by) % options.len();
                set(model, next);
            }
            Control::Field(field) => {
                if !field(model).key(key) {
                    return None;
                }
            }
            Control::Number { min, max, get, set, typed } => {
                let value = get(model);
                let text = match (key.name, key.typed()) {
                    (KeyName::Up | KeyName::Right, _) => {
                        *typed = None;
                        set(model, (value + 1).clamp(*min, *max));
                        return Some(Response::default());
                    }
                    (KeyName::Down | KeyName::Left, _) => {
                        *typed = None;
                        set(model, (value - 1).clamp(*min, *max));
                        return Some(Response::default());
                    }
                    (KeyName::Backspace, _) => {
                        let mut text = typed.clone().unwrap_or_else(|| value.to_string());
                        text.pop();
                        text
                    }
                    (_, Some(digit)) if digit.is_ascii_digit() => format!("{}{digit}", typed.as_deref().unwrap_or_default()),
                    _ => return None,
                };
                if text.len() <= 3 {
                    let number = text.parse().unwrap_or(0);
                    *typed = Some(text);
                    if (*min..=*max).contains(&number) {
                        set(model, number);
                    }
                }
            }
            _ => return None,
        }
        Some(Response::default())
    }

    /// 单击控件中的第 `column` 列。
    fn click(&mut self, model: &mut M, column: i32) -> Response<A> {
        match &mut self.control {
            Control::Check { get, set, .. } => {
                let on = get(model);
                set(model, !on);
            }
            Control::Choice { options, set, .. } => {
                let mut end = 0;
                for (i, option) in options.iter().enumerate() {
                    end += width::of(option) + 3;
                    if column < end {
                        set(model, i);
                        break;
                    }
                }
            }
            Control::Field(field) => field(model).click(column - 1, false),
            Control::Number { min, max, get, set, typed } => {
                let value = get(model);
                if column <= 2 || column >= 6 {
                    *typed = None;
                    set(model, if column <= 2 { value - 1 } else { value + 1 }.clamp(*min, *max));
                }
            }
            Control::Button { action, .. } => return action(model),
            Control::Link { action, .. } => action(model),
            Control::Label { .. } | Control::Paint(_) => {}
        }
        Response::default()
    }
}

/// `M` 是各控件编辑的数据，`A` 是主界面。
pub struct Dialog<M, A> {
    title: &'static str,
    model: M,
    content_width: i32,
    content_height: i32,
    widgets: Vec<Widget<M, A>>,
    focus: Option<usize>,
    area: Area,
    /// 窗口放不下时内容的滚动量。
    shift_x: i32,
    shift_y: i32,
}

impl<M, A> Dialog<M, A> {
    pub fn new(title: &'static str, content_width: i32, content_height: i32, model: M) -> Self {
        Self {
            title,
            model,
            content_width,
            content_height,
            widgets: Vec::new(),
            focus: None,
            area: Area::default(),
            shift_x: 0,
            shift_y: 0,
        }
    }

    fn add(&mut self, left: i32, top: i32, span: i32, control: Control<M, A>) -> &mut Widget<M, A> {
        self.widgets.push(Widget { left, top, span, enabled: Box::new(|_| true), control });
        self.widgets.last_mut().expect("刚刚加入")
    }

    pub fn label(&mut self, left: i32, top: i32, text: &'static str) -> &mut Widget<M, A> {
        self.add(left, top, 0, Control::Label { text, heading: false })
    }

    pub fn heading(&mut self, left: i32, top: i32, text: &'static str) {
        self.add(left, top, 0, Control::Label { text, heading: true });
    }

    pub fn check(
        &mut self,
        left: i32,
        top: i32,
        label: &'static str,
        get: impl Fn(&M) -> bool + 'static,
        set: impl Fn(&mut M, bool) + 'static,
    ) -> &mut Widget<M, A> {
        self.add(left, top, width::of(label) + 4, Control::Check { label, get: Box::new(get), set: Box::new(set) })
    }

    pub fn choice(
        &mut self,
        left: i32,
        top: i32,
        options: &'static [&'static str],
        get: impl Fn(&M) -> usize + 'static,
        set: impl Fn(&mut M, usize) + 'static,
    ) -> &mut Widget<M, A> {
        let span = options.iter().map(|option| width::of(option) + 3).sum();
        self.add(left, top, span, Control::Choice { options, get: Box::new(get), set: Box::new(set) })
    }

    pub fn field(&mut self, left: i32, top: i32, span: i32, field: impl Fn(&mut M) -> &mut TextField + 'static) {
        self.add(left, top, span, Control::Field(Box::new(field)));
    }

    pub fn number(
        &mut self,
        left: i32,
        top: i32,
        (min, max): (usize, usize),
        get: impl Fn(&M) -> usize + 'static,
        set: impl Fn(&mut M, usize) + 'static,
    ) -> &mut Widget<M, A> {
        self.add(left, top, 9, Control::Number { min, max, get: Box::new(get), set: Box::new(set), typed: None })
    }

    pub fn button(
        &mut self,
        left: i32,
        top: i32,
        label: &'static str,
        action: impl Fn(&mut M) -> Response<A> + 'static,
    ) -> &mut Widget<M, A> {
        self.add(left, top, width::of(label) + 4, Control::Button { label, action: Box::new(action), default: false })
    }

    /// 在文本框等控件中按回车时触发的按钮。
    pub fn default_button(
        &mut self,
        left: i32,
        top: i32,
        label: &'static str,
        action: impl Fn(&mut M) -> Response<A> + 'static,
    ) -> &mut Widget<M, A> {
        self.add(left, top, width::of(label) + 4, Control::Button { label, action: Box::new(action), default: true })
    }

    pub fn link(&mut self, left: i32, top: i32, label: &'static str, action: impl Fn(&mut M) + 'static) {
        self.add(left, top, width::of(label), Control::Link { label, action: Box::new(action) });
    }

    pub fn paint(&mut self, left: i32, top: i32, painter: impl Fn(&M, &mut Screen, &Theme, i32, i32) + 'static) {
        self.add(left, top, 0, Control::Paint(Box::new(painter)));
    }

    /// 让最后加入的控件获得焦点。
    pub fn focus_last(&mut self) {
        self.focus = self.widgets.len().checked_sub(1);
    }

    fn left(&self) -> i32 {
        self.area.x + SIDE - self.shift_x
    }

    fn top(&self) -> i32 {
        self.area.y + TOP - self.shift_y
    }

    fn scroll(&mut self, dx: i32, dy: i32) {
        self.shift_x = (self.shift_x + dx).min(self.content_width + 2 * SIDE - self.area.width).max(0);
        self.shift_y = (self.shift_y + dy).min(self.content_height + TOP + BOTTOM - self.area.height).max(0);
    }

    /// 转到下一个（`by` 为 1）或上一个（-1）可以获得焦点的控件，并滚动到能看见它。
    fn move_focus(&mut self, by: i32) {
        let all: Vec<_> = (0..self.widgets.len()).filter(|&i| self.widgets[i].focusable(&self.model)).collect();
        let Some(last) = all.len().checked_sub(1) else { return };
        let current = self.focus.and_then(|focus| all.iter().position(|&i| i == focus));
        let next = match current {
            Some(index) => (index as i32 + by).rem_euclid(all.len() as i32) as usize,
            None => {
                if by > 0 {
                    0
                } else {
                    last
                }
            }
        };
        self.focus = Some(all[next]);
        let widget = &self.widgets[all[next]];
        self.shift_x = self.shift_x.min(widget.left).max(widget.left + widget.span - (self.area.width - 2 * SIDE));
        self.shift_y = self.shift_y.min(widget.top).max(widget.top + 1 - (self.area.height - TOP - BOTTOM));
    }
}

impl<M, A> Popup<A> for Dialog<M, A> {
    fn layout(&mut self, screen: &Screen) {
        self.area.width = screen.width.min(self.content_width + 2 * SIDE);
        self.area.height = screen.height.min(self.content_height + TOP + BOTTOM);
        self.scroll(0, 0);
        self.area.x = ((screen.width - self.area.width) / 2).max(0);
        self.area.y = ((screen.height - self.area.height) / 2).max(0);
    }

    fn area(&self) -> Area {
        self.area
    }

    fn draw(&mut self, screen: &mut Screen, theme: &Theme) {
        let (left, top) = (self.left(), self.top());
        draw_frame(screen, theme, self.area, Some(self.title));
        screen.clip_rows(self.area.y + TOP - 1, self.area.y + self.area.height - 1);
        for (i, widget) in self.widgets.iter_mut().enumerate() {
            let at = (left + widget.left, top + widget.top);
            widget.draw(&mut self.model, screen, theme, at, self.focus == Some(i));
        }
        screen.unclip();
        // 内容可能画到了边框上。
        if self.area.width < self.content_width + 2 * SIDE {
            draw_sides(screen, theme, self.area);
        }
    }

    fn key(&mut self, key: &Key) -> Response<A> {
        match key.name {
            KeyName::Esc => return Response::close(),
            KeyName::Tab => {
                self.move_focus(if key.shift() { -1 } else { 1 });
                return Response::default();
            }
            _ => {}
        }
        if let Some(response) = self.focus.and_then(|focus| self.widgets[focus].key(&mut self.model, key)) {
            return response;
        }
        match key.name {
            KeyName::Enter => {
                let is_default = |widget: &&mut Widget<M, A>| matches!(widget.control, Control::Button { default: true, .. });
                if let Some(button) = self.widgets.iter_mut().find(is_default)
                    && button.focusable(&self.model)
                {
                    return button.click(&mut self.model, 0);
                }
            }
            KeyName::Down | KeyName::Right => self.move_focus(1),
            KeyName::Up | KeyName::Left => self.move_focus(-1),
            _ => {}
        }
        Response::default()
    }

    fn mouse(&mut self, mouse: &Mouse) -> Response<A> {
        if mouse.action == Action::Wheel {
            let by = 2 * mouse.direction();
            if mouse.is_horizontal() { self.scroll(by, 0) } else { self.scroll(0, by) }
        }
        if !mouse.is_press() || mouse.button != 0 {
            return Response::default();
        }
        let (x, y) = (mouse.x - self.left(), mouse.y - self.top());
        let hit = |widget: &Widget<M, A>| y == widget.top && (widget.left..widget.left + widget.span).contains(&x);
        match self.widgets.iter().position(hit) {
            Some(index) if self.widgets[index].focusable(&self.model) => {
                self.focus = Some(index);
                let widget = &mut self.widgets[index];
                widget.click(&mut self.model, x - widget.left)
            }
            _ => Response::default(),
        }
    }

    fn paste(&mut self, text: &str) {
        if let Some(Widget { control: Control::Field(field), .. }) = self.focus.map(|focus| &self.widgets[focus]) {
            field(&mut self.model).insert(text);
        }
    }
}
