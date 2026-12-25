//! The "Open at login (hidden)" setting: a LaunchAgent that starts ChiBeChi
//! with no window when the user logs in, so History starts recording then.

use std::fs;
use std::io;
use std::path::Path;

use gpui::App;

use crate::settings;

/// The argument that starts ChiBeChi with no window.
pub const HIDDEN: &str = "--hidden";

/// The LaunchAgent's name, which is also its file name.
const LABEL: &str = "io.github.mohokh67.chibechi";

/// Writes or removes the LaunchAgent to match the setting, now and after
/// each change. Writing it at each launch keeps its program path current
/// when ChiBeChi moves.
pub fn init(cx: &mut App) {
    let mut applied = None;
    let mut apply = move |cx: &mut App| {
        let on = settings::get(cx).open_at_login;
        if applied == Some(on) {
            return;
        }
        applied = Some(on);
        if let Err(error) = set(on) {
            let change = if on { "turn on" } else { "turn off" };
            eprintln!("ChiBeChi could not {change} opening at login: {error}");
        }
    };
    apply(cx);
    settings::observe_app(cx, apply);
}

fn set(on: bool) -> io::Result<()> {
    let folder = std::env::home_dir()
        .ok_or_else(|| io::Error::other("no home folder"))?
        .join("Library/LaunchAgents");
    set_launch_agent(&folder, &std::env::current_exe()?, on)
}

/// Writes the LaunchAgent that starts `program` hidden at login into
/// `folder`, or removes it.
fn set_launch_agent(folder: &Path, program: &Path, on: bool) -> io::Result<()> {
    let file = folder.join(format!("{LABEL}.plist"));
    if on {
        fs::create_dir_all(folder)?;
        fs::write(file, launch_agent(program))
    } else {
        match fs::remove_file(file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

/// The LaunchAgent property list. launchd runs it once, when the user logs
/// in, and never restarts it, so Cmd-Q still stops ChiBeChi.
fn launch_agent(program: &Path) -> String {
    let program = escape(&program.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{program}</string>
		<string>{HIDDEN}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
</dict>
</plist>
"#
    )
}

/// `text` with the characters XML gives a meaning written as entities.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;

    use super::*;

    fn temp_folder(test: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "chibechi-open-at-login-{test}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    /// A value of the LaunchAgent file, read by macOS's own `plutil` in
    /// `format` ("json" for a list, "raw" for a single value).
    fn read(file: &Path, key: &str, format: &str) -> String {
        let output = Command::new("/usr/bin/plutil")
            .args(["-extract", key, format, "-o", "-"])
            .arg(file)
            .output()
            .unwrap();
        assert!(output.status.success(), "plutil could not read {key}");
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn turning_it_on_adds_a_launch_agent_that_starts_chibechi_hidden_at_login() {
        let folder = temp_folder("on");
        let program = Path::new("/Applications/Chi & <Be>.app/Contents/MacOS/chibechi");

        set_launch_agent(&folder, program, true).unwrap();

        let file = folder.join("io.github.mohokh67.chibechi.plist");
        assert_eq!(
            read(&file, "ProgramArguments", "json"),
            r#"["\/Applications\/Chi & <Be>.app\/Contents\/MacOS\/chibechi","--hidden"]"#
        );
        assert_eq!(read(&file, "RunAtLoad", "raw"), "true\n");
        assert_eq!(read(&file, "Label", "raw"), "io.github.mohokh67.chibechi\n");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn turning_it_off_removes_the_launch_agent_even_when_there_is_none() {
        let folder = temp_folder("off");
        let program = Path::new("/Applications/ChiBeChi.app/Contents/MacOS/chibechi");
        set_launch_agent(&folder, program, true).unwrap();

        set_launch_agent(&folder, program, false).unwrap();
        set_launch_agent(&folder, program, false).unwrap();

        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        fs::remove_dir_all(&folder).unwrap();
    }
}
