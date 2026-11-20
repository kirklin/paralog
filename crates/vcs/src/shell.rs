use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, ensure};

/// Printed before the environment, to tell it from what the shell's startup files print.
const MARKER: &str = "_PARALOG_ENVIRONMENT_FOLLOWS_";

/// The environment `shell` sets up when the user logs in, as a terminal has it. Started from
/// the Finder, the app has the system's environment, without what the startup files add,
/// such as the search path of the tools Git hooks run.
pub fn login_environment(shell: &Path) -> Result<Vec<(OsString, OsString)>> {
    let output = Command::new(shell)
        .args([
            "-l",
            "-i",
            "-c",
            &format!("printf '%s' {MARKER}; /usr/bin/env -0"),
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .with_context(|| format!("{} can be started", shell.display()))?;
    ensure!(
        output.status.success(),
        "{} could not list its environment",
        shell.display()
    );
    listed(&output.stdout)
}

/// The variables `env -0` printed after the marker.
fn listed(stdout: &[u8]) -> Result<Vec<(OsString, OsString)>> {
    let start = stdout
        .windows(MARKER.len())
        .rposition(|window| window == MARKER.as_bytes())
        .context("the shell printed its environment")?
        + MARKER.len();
    stdout[start..]
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let equals = entry
                .iter()
                .position(|byte| *byte == b'=')
                .with_context(|| {
                    format!(
                        "“{}” is a variable and its value",
                        String::from_utf8_lossy(entry)
                    )
                })?;
            Ok((
                OsString::from_vec(entry[..equals].to_vec()),
                OsString::from_vec(entry[equals + 1..].to_vec()),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_variables_after_what_startup_files_print() {
        let mut stdout = b"Last login: today\nwelcome back\n".to_vec();
        stdout.extend_from_slice(MARKER.as_bytes());
        stdout.extend_from_slice(b"PATH=/opt/tools/bin:/usr/bin\0EMPTY=\0EQUALS=a=b\0");
        assert_eq!(
            listed(&stdout).unwrap(),
            [
                ("PATH".into(), "/opt/tools/bin:/usr/bin".into()),
                ("EMPTY".into(), "".into()),
                ("EQUALS".into(), "a=b".into()),
            ]
        );
        assert!(listed(b"no environment here").is_err());
    }

    #[test]
    fn asks_a_login_shell() {
        let environment = login_environment(Path::new("/bin/sh")).unwrap();
        let path = environment
            .iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.to_string_lossy().into_owned())
            .expect("the shell has a search path");
        assert!(path.split(':').any(|folder| folder == "/usr/bin"), "{path}");
    }
}
