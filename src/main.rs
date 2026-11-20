use std::path::PathBuf;

use gpui::App;
use paralog::remote::askpass;

fn main() {
    if let Some(connection) = std::env::var_os(askpass::ASKPASS_VARIABLE) {
        let prompt = std::env::args().nth(1).unwrap_or_default();
        let connection = connection
            .into_string()
            .expect("the prompt connection is plain text");
        std::process::exit(askpass::ask(&connection, &prompt));
    }
    let folder = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().expect("the current folder can be read"));
    let executable = std::env::current_exe().expect("the app knows where it runs from");
    askpass::start(&executable).expect("git can ask for passwords through the app");
    gpui_platform::application().run(move |cx: &mut App| {
        paralog::init(cx);
        paralog::workspace::open_window(&folder, cx).expect("the folder opens");
        cx.activate(true);
    });
}
