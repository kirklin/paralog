use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context as _, Result};

/// The variable that tells the executable it runs for git, holding where to ask and the
/// token that proves it was started by this app.
pub const ASKPASS_VARIABLE: &str = "PARALOG_ASKPASS";

/// A prompt waiting for the user's answer; `None` means the user declined.
pub struct Request {
    pub prompt: String,
    reply: Sender<Option<String>>,
}

impl Request {
    pub fn answer(self, answer: Option<String>) {
        self.reply.send(answer).ok();
    }
}

static PENDING: OnceLock<Arc<Mutex<VecDeque<Request>>>> = OnceLock::new();

fn pending() -> &'static Arc<Mutex<VecDeque<Request>>> {
    PENDING.get_or_init(Arc::default)
}

/// The next prompt waiting for an answer, for the window to ask.
pub fn next_request() -> Option<Request> {
    pending()
        .lock()
        .expect("the queue of prompts is intact")
        .pop_front()
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).context("the system gives random bytes")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Lets git ask the user for passwords and passphrases: git runs `executable`, the app's own
/// binary, as `GIT_ASKPASS` and `SSH_ASKPASS`, and that process hands the prompt to the
/// running app over a local connection and prints what the user typed. Applies to every git
/// command run afterwards; calling it again does nothing.
pub fn start(executable: &Path) -> Result<()> {
    static STARTED: Mutex<bool> = Mutex::new(false);
    let mut started = STARTED
        .lock()
        .expect("the prompt listener's state is intact");
    if *started {
        return Ok(());
    }
    let listener = TcpListener::bind("127.0.0.1:0").context("a local port can be opened")?;
    let address = listener.local_addr().context("the local port is known")?;
    let token = random_token()?;
    let expected = token.clone();
    std::thread::Builder::new()
        .name("askpass".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let expected = expected.clone();
                std::thread::spawn(move || serve(stream, &expected));
            }
        })
        .context("the prompt listener can start")?;
    let value = format!("{address} {token}");
    let executable = executable.as_os_str().to_owned();
    vcs::command::set_environment(vec![
        (ASKPASS_VARIABLE.into(), value.into()),
        ("GIT_ASKPASS".into(), executable.clone()),
        ("SSH_ASKPASS".into(), executable),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
    ]);
    *started = true;
    Ok(())
}

/// Reads one prompt from the executable, waits for the user and writes the answer back.
fn serve(stream: TcpStream, expected: &str) {
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader_stream);
    let mut token = String::new();
    let mut prompt = String::new();
    if reader.read_line(&mut token).is_err() || token.trim_end() != expected {
        return;
    }
    if reader.read_line(&mut prompt).is_err() {
        return;
    }
    let (reply, answer) = channel();
    pending()
        .lock()
        .expect("the queue of prompts is intact")
        .push_back(Request {
            prompt: prompt.trim_end().to_owned(),
            reply,
        });
    let line = match answer.recv() {
        Ok(Some(text)) => format!("+{text}\n"),
        _ => "-\n".to_owned(),
    };
    let mut stream = stream;
    stream.write_all(line.as_bytes()).ok();
}

/// Runs in the executable started by git: asks the app for an answer to `prompt` through
/// `connection`, the value of [`ASKPASS_VARIABLE`], and prints it. Returns the exit code.
pub fn ask(connection: &str, prompt: &str) -> i32 {
    let Some((address, token)) = connection.split_once(' ') else {
        return 1;
    };
    let Ok(mut stream) = TcpStream::connect(address) else {
        return 1;
    };
    let request = format!("{token}\n{}\n", prompt.replace('\n', " "));
    if stream.write_all(request.as_bytes()).is_err() {
        return 1;
    }
    let mut line = String::new();
    if BufReader::new(stream).read_line(&mut line).is_err() {
        return 1;
    }
    match line.trim_end_matches('\n').strip_prefix('+') {
        Some(answer) => {
            println!("{answer}");
            0
        }
        None => 1,
    }
}

/// The prompt in the interface's language, for the prompts git and ssh usually show; others
/// keep their own words.
pub fn describe(prompt: &str) -> String {
    use crate::i18n::{fill, t};

    let prompt = prompt.trim().trim_end_matches(':').trim_end();
    let patterns = [
        (r"^Username for '(.+)'$", t().prompt_username),
        (r"^Password for '(.+)'$", t().prompt_password),
        (r"^Enter passphrase for key '(.+)'$", t().prompt_passphrase),
        (r"^Enter passphrase for (.+)$", t().prompt_passphrase),
    ];
    for (pattern, text) in patterns {
        let pattern = regex::Regex::new(pattern).expect("the prompt patterns are valid");
        if let Some(found) = pattern.captures(prompt) {
            return fill(text, &[("target", &&found[1])]);
        }
    }
    prompt.to_owned()
}

/// Whether the prompt asks for something secret, to hide it while typed.
pub fn is_secret(prompt: &str) -> bool {
    regex::Regex::new(r"(?i)password|passphrase|token|\bpin\b")
        .expect("the pattern is valid")
        .is_match(prompt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LANGUAGE_LOCK, Locale, set_locale};

    #[test]
    fn prompts_read_in_the_interface_language() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        set_locale(Locale::ZhCn);
        assert_eq!(
            describe("Username for 'https://github.com': "),
            "https://github.com 的用户名"
        );
        assert_eq!(
            describe("Enter passphrase for key '/home/kirk/.ssh/id_ed25519': "),
            "密钥 /home/kirk/.ssh/id_ed25519 的密码"
        );
        assert_eq!(
            describe("Enter passphrase for /home/kirk/.ssh/id_rsa: "),
            "密钥 /home/kirk/.ssh/id_rsa 的密码"
        );
        let question = "Are you sure you want to continue connecting (yes/no/[fingerprint])?";
        assert_eq!(describe(&format!("{question} ")), question);
    }

    #[test]
    fn hides_what_is_secret() {
        assert!(is_secret("Password for 'https://kirk@github.com': "));
        assert!(is_secret(
            "Enter passphrase for key '/home/kirk/.ssh/id_ed25519': "
        ));
        assert!(is_secret("Enter PIN for 'ECDSA-SK key': "));
        assert!(!is_secret("Username for 'https://github.com': "));
        assert!(!is_secret(
            "Are you sure you want to continue connecting (yes/no/[fingerprint])? "
        ));
    }
}
