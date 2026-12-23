//! 界面与日志的颜色，全部由终端的前景、背景与 16 色算出，因此与 Winc 当前主题一致。

use crate::images::Style;
use crate::util::{hash, round};

/// `0xRRGGBB` 形式的颜色，或 [`DEFAULT`]。
pub type Color = i32;

/// 使用终端自己的前景色或背景色。
pub const DEFAULT: Color = -1;

/// 终端颜色的编号：0–15 为 16 色，之后是前景与背景。
pub const FOREGROUND: usize = 16;
pub const BACKGROUND: usize = 17;
pub const COUNT: usize = 18;

const RED: usize = 1;
const GREEN: usize = 2;
const YELLOW: usize = 3;
const BLUE: usize = 4;
const MAGENTA: usize = 5;
const CYAN: usize = 6;

/// 终端没有应答时使用的颜色。
const FALLBACK_DARK: [Color; COUNT] = [
    0x2A2E36, 0xEC7A7A, 0x8EC48A, 0xDDBB6E, 0x6FA6EE, 0xC890D0, 0x5FC6C2, 0xC9CED6, 0x6B7280, 0xF59A98, 0xA6D6A0, 0xEBCD88, 0x91BCF5,
    0xDAAAE0, 0x80DAD6, 0xEEF0F4, 0xD4D8DF, 0x1B1E24,
];
const FALLBACK_LIGHT: [Color; COUNT] = [
    0x24272E, 0xC23B3B, 0x2E7D32, 0x8A6400, 0x2563C9, 0x8E3FB0, 0x0F7480, 0x6B7280, 0x575E6A, 0xD14B4B, 0x3C8F3F, 0x9E7400, 0x3577E0,
    0xA052C4, 0x1A8794, 0xB4B9C2, 0x24272E, 0xFBFBFC,
];

/// 标签颜色取色时经过的色相，按色环排列。
const HUES: [usize; 6] = [RED, YELLOW, GREEN, CYAN, BLUE, MAGENTA];
/// 相邻两个色相之间的颜色数。
const HUE_STEPS: usize = 4;
/// 普通色与亮色各一半。
const TAGS: usize = HUES.len() * HUE_STEPS * 2;
/// 标签颜色与背景的最低对比度。
const TAG_CONTRAST: f64 = 4.0;
/// 控件与弹窗的圆角半径，单位为点。
const CONTROL_RADIUS: i32 = 4;
const POPUP_RADIUS: i32 = 8;

pub struct Theme {
    /// 以下三项按日志级别排列。
    pub level_text: [Color; 6],
    pub level_back: [Color; 6],
    pub message: [Color; 6],
    tags: [Color; TAGS],
    pub chip_back: Color,
    pub field: Color,
    pub border: Color,
    pub muted: Color,
    pub icon: Color,
    pub popup: Color,
    pub selected: Color,
    pub text_selection: Color,
    pub hover: Color,
    /// 实心的强调色，用于主按钮与当前列表项，文字用 `primary_text`。
    pub primary: Color,
    pub primary_text: Color,
    pub accent: Color,
    pub link: Color,
    pub user_input: Color,
    pub error: Color,
    /// 悬停与按下（已选中或已打开）的按钮。
    pub hover_button: Style,
    pub pressed_button: Style,
    /// 输入框与下拉框。
    pub control: Style,
    pub hover_control: Style,
    pub focused_control: Style,
    pub frame: Style,
    pub selected_row: Style,
    pub banner: Color,
    pub fold_text: Color,
    pub fold_back: Color,
    pub matched: Color,
    pub current_match: Color,
}

impl Theme {
    /// `colors` 按上面的编号排列，未知的颜色为 [`DEFAULT`]。
    pub fn new(colors: &[Color; COUNT]) -> Self {
        let dark = colors[BACKGROUND] == DEFAULT || luminance(colors[BACKGROUND]) < 0.2;
        let base = if dark { FALLBACK_DARK } else { FALLBACK_LIGHT };
        let c: [Color; COUNT] = std::array::from_fn(|i| if colors[i] == DEFAULT { base[i] } else { colors[i] });
        let fore = c[FOREGROUND];
        let back = c[BACKGROUND];
        let toward = |color, amount| mix(back, color, amount);
        let field = toward(fore, 0.07);
        let border = toward(fore, 0.2);
        let muted = toward(fore, 0.55);
        let popup = toward(fore, 0.025);
        let hover = toward(fore, 0.12);
        let selected = toward(c[BLUE], 0.2);
        let primary = c[BLUE];
        let level_back =
            [toward(fore, 0.18), toward(c[BLUE], 0.3), toward(c[GREEN], 0.3), toward(c[YELLOW], 0.35), c[RED], mix(c[RED], 0x000000, 0.35)];
        let tags = std::array::from_fn(|i| {
            // 前一半取普通色，后一半取亮色。
            let bright = if i < TAGS / 2 { 0 } else { 8 };
            let step = i % (TAGS / 2);
            let from = c[HUES[step / HUE_STEPS] + bright];
            let to = c[HUES[(step / HUE_STEPS + 1) % HUES.len()] + bright];
            let mut color = mix(from, to, (step % HUE_STEPS) as f64 / HUE_STEPS as f64);
            for _ in 0..10 {
                if contrast(color, back) >= TAG_CONTRAST {
                    break;
                }
                color = mix(color, fore, 0.15);
            }
            color
        });
        Self {
            level_text: level_back.map(|color| readable(color, fore, back)),
            level_back,
            message: [fore, c[CYAN], c[GREEN], c[YELLOW], c[RED], c[RED]],
            tags,
            chip_back: toward(c[GREEN], 0.16),
            field,
            border,
            muted,
            icon: toward(fore, 0.75),
            popup,
            selected,
            text_selection: toward(c[BLUE], 0.3),
            hover,
            primary,
            primary_text: readable(primary, fore, back),
            accent: c[YELLOW],
            link: c[BLUE],
            user_input: c[GREEN],
            error: c[RED],
            hover_button: outlined(hover, toward(fore, 0.2)),
            pressed_button: outlined(toward(fore, 0.17), toward(fore, 0.3)),
            control: Style { fallback: field, ..outlined(DEFAULT, toward(fore, 0.24)) },
            hover_control: Style { fallback: hover, ..outlined(DEFAULT, toward(fore, 0.42)) },
            focused_control: Style { fill: DEFAULT, border: primary, radius: CONTROL_RADIUS, line: 2, fallback: field },
            frame: Style { fill: popup, border, radius: POPUP_RADIUS, line: 1, fallback: popup },
            selected_row: solid(selected),
            banner: toward(c[YELLOW], 0.14),
            fold_text: muted,
            fold_back: hover,
            matched: toward(c[YELLOW], 0.3),
            current_match: toward(c[YELLOW], 0.6),
        }
    }

    pub fn tag(&self, tag: &str) -> Color {
        self.tags[hash(tag).rem_euclid(TAGS as i32) as usize]
    }
}

/// 与控件同样圆角、没有边框的底板。
pub fn solid(fill: Color) -> Style {
    outlined(fill, fill)
}

/// 与控件同样圆角、边框为一点的底板。
pub fn outlined(fill: Color, border: Color) -> Style {
    Style { fill, border, radius: CONTROL_RADIUS, line: 1, fallback: fill }
}

/// 从 `from` 向 `to` 混合，`amount` 为后者所占比例。
fn mix(from: Color, to: Color, amount: f64) -> Color {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let a = f64::from(from >> shift & 255);
        let b = f64::from(to >> shift & 255);
        color | round(a + (b - a) * amount) << shift
    })
}

/// 两个文字颜色中在 `back` 上更清楚的一个。
fn readable(back: Color, first: Color, second: Color) -> Color {
    if contrast(first, back) >= contrast(second, back) { first } else { second }
}

/// WCAG 对比度，范围 1–21。
pub fn contrast(a: Color, b: Color) -> f64 {
    let x = luminance(a);
    let y = luminance(b);
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn luminance(color: Color) -> f64 {
    let linear = |shift: i32| {
        let v = f64::from(color >> shift & 255) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::LogLevel;

    #[test]
    fn colors_are_readable() {
        // Winc 的浅色主题 Paper。
        let paper = [
            0x2A2824, 0xBA3737, 0x2C772F, 0x846000, 0x245EC0, 0x8A3CA9, 0x0E6E7A, 0x67625A, 0x55504A, 0xC94646, 0x388839, 0x966E00,
            0x3370D6, 0x9A4FBC, 0x18818D, 0xB3ADA2, 0x2A2824, 0xFCFBF7,
        ];
        let light = Theme::new(&paper);
        assert_eq!(light.message[LogLevel::Error as usize], 0xBA3737);
        assert_eq!(light.link, 0x245EC0);
        for (colors, back) in [([DEFAULT; COUNT], 0x1B1E24), (paper, 0xFCFBF7)] {
            let theme = Theme::new(&colors);
            assert!((0..500).all(|i| contrast(theme.tag(&format!("Tag{i}")), back) >= 4.0));
            assert!(theme.level_text.iter().zip(theme.level_back).all(|(text, back)| contrast(*text, back) >= 4.0));
        }
    }
}
