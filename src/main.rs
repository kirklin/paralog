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
    // Started outside a terminal, as from the Finder, Git runs in the environment of the
    // user's login shell, for it and its hooks to find the tools a terminal finds.
    if std::env::var_os("TERM").is_none() {
        let shell = std::env::var_os("SHELL").expect("the system tells the user's login shell");
        vcs::command::use_login_environment(PathBuf::from(shell));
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
