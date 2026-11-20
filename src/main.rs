use std::path::PathBuf;

use gpui::App;

fn main() {
    let folder = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().expect("the current folder can be read"));
    gpui_platform::application().run(move |cx: &mut App| {
        paralog::init(cx);
        paralog::workspace::open_window(&folder, cx).expect("the folder opens");
        cx.activate(true);
    });
}
