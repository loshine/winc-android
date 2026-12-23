//! 以 Logcat 窗口为主界面的弹窗。

use crate::logcat::app::App;
use crate::ui::{dialog, file_chooser, menu, popup};

pub type Popup = dyn popup::Popup<App>;
pub type Response = popup::Response<App>;
pub type Task = popup::Task<App>;
pub type Item = menu::Item<App>;
pub type Menu = menu::Menu<App>;
pub type Dialog<M> = dialog::Dialog<M, App>;
pub type FileChooser = file_chooser::FileChooser<App>;
