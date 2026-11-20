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
    let folders: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let executable = std::env::current_exe().expect("the app knows where it runs from");
    askpass::start(&executable).expect("git can ask for passwords through the app");
    let application = gpui_platform::application();
    application.on_reopen(paralog::windows::reopen);
    application.run(move |cx: &mut App| {
        paralog::init(cx, paralog::settings::default_file());
        paralog::windows::start(folders, cx);
        cx.activate(true);
    });
}
