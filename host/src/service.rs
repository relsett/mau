//! Running the host at login: a launchd agent on the Mac, a systemd user unit on Linux. Both
//! give it a PATH that finds tmux, herdr, claude and codex.

use std::path::{Path, PathBuf};

use anyhow::Result;

fn home() -> Result<String> {
    Ok(std::env::var("HOME")?)
}

/// Where the agents usually are, in front of the system's own folders.
fn service_path(home: &str) -> String {
    format!("{home}/.local/bin:{home}/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")
}

#[cfg(target_os = "macos")]
const LABEL: &str = "app.mau.host";

#[cfg(target_os = "macos")]
fn plist_path() -> Result<PathBuf> {
    Ok(PathBuf::from(home()?).join(format!("Library/LaunchAgents/{LABEL}.plist")))
}

/// Starts the host now and at every login; says where its log goes.
#[cfg(target_os = "macos")]
pub fn install(exe: &Path) -> Result<String> {
    let home = home()?;
    let path = service_path(&home);
    let log = format!("{home}/Library/Logs/mau-host.log");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{exe}</string></array>
  <key>EnvironmentVariables</key><dict><key>PATH</key><string>{path}</string><key>LANG</key><string>en_US.UTF-8</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict></plist>
"#,
        exe = exe.display()
    );
    let p = plist_path()?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(&p, plist)?;
    let domain = format!("gui/{}", crate::uid());
    let _ = std::process::Command::new("launchctl").args(["bootout", &format!("{domain}/{LABEL}")]).status();
    // bootout returns before the old service is gone; bootstrap fails ("5: Input/output
    // error") until it is, so it is tried again for a few seconds.
    let mut ok = false;
    for _ in 0..20 {
        let out = std::process::Command::new("launchctl").args(["bootstrap", &domain, &p.to_string_lossy()]).output()?;
        ok = out.status.success();
        if ok {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    anyhow::ensure!(ok, "launchctl bootstrap failed");
    Ok(log)
}

#[cfg(target_os = "macos")]
pub fn uninstall() -> Result<()> {
    let domain = format!("gui/{}", crate::uid());
    let _ = std::process::Command::new("launchctl").args(["bootout", &format!("{domain}/{LABEL}")]).status();
    let _ = std::fs::remove_file(plist_path()?);
    Ok(())
}

#[cfg(not(target_os = "macos"))]
const UNIT: &str = "mau-host.service";

#[cfg(not(target_os = "macos"))]
fn unit_path() -> Result<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|d| d.is_absolute());
    Ok(config.unwrap_or_else(|| PathBuf::from(home().unwrap_or_default()).join(".config")).join("systemd/user").join(UNIT))
}

/// A value for systemd's ExecStart= (`exec`) or Environment=: in double quotes, with its own
/// quotes and backslashes escaped and `%` (systemd's specifiers) doubled; `$` too in ExecStart=,
/// the only one of the two that expands variables. A line break could start a line of its own
/// in the unit: refused.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn quoted(value: &str, exec: bool) -> Result<String> {
    anyhow::ensure!(!value.contains(['\n', '\r']), "a line break in {value:?}");
    let mut v = value.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%");
    if exec {
        v = v.replace('$', "$$");
    }
    Ok(format!("\"{v}\""))
}

/// The systemd user unit that runs `exe`. Restarts on any exit, like launchd's KeepAlive; that
/// also covers a start before the network is up at boot (a user unit can't wait for
/// network-online.target). The service gets no locale of its own, so `russian` (what the
/// person who installed it prefers) goes in as `MAU_LANG`.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn unit(exe: &Path, home: &str, russian: bool) -> Result<String> {
    Ok(format!(
        "[Unit]\n\
         Description=Mau host: the agents here, on your phone\n\
         \n\
         [Service]\n\
         ExecStart={exe}\n\
         Environment={path}\n\
         Environment=LANG=C.UTF-8\n\
         Environment=MAU_LANG={lang}\n\
         WorkingDirectory=%h\n\
         Restart=always\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exe = quoted(&exe.to_string_lossy(), true)?,
        path = quoted(&format!("PATH={}", service_path(home)), false)?,
        lang = if russian { "ru" } else { "en" },
    ))
}

#[cfg(not(target_os = "macos"))]
fn systemctl(args: &[&str]) -> Result<()> {
    let out = std::process::Command::new("systemctl").arg("--user").args(args).output()?;
    anyhow::ensure!(out.status.success(), "systemctl --user {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn install(exe: &Path) -> Result<String> {
    let home = home()?;
    let p = unit_path()?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(&p, unit(exe, &home, crate::push::prefers_russian())?)?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", UNIT])?;
    // Picks up a new binary or unit when the host already runs.
    systemctl(&["restart", UNIT])?;
    if !lingers() {
        eprintln!(
            "Without lingering, systemd stops Mau when you log out and starts it only at your next login: sudo loginctl enable-linger {}",
            std::env::var("USER").unwrap_or_else(|_| "$USER".into())
        );
    }
    Ok(format!("journalctl --user -u {UNIT}"))
}

/// Whether systemd keeps this user's services running without a login session.
#[cfg(not(target_os = "macos"))]
fn lingers() -> bool {
    let user = std::env::var("USER").unwrap_or_default();
    !user.is_empty() && Path::new("/var/lib/systemd/linger").join(user).exists()
}

#[cfg(not(target_os = "macos"))]
pub fn uninstall() -> Result<()> {
    let _ = systemctl(&["disable", "--now", UNIT]);
    let _ = std::fs::remove_file(unit_path()?);
    let _ = systemctl(&["daemon-reload"]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_runs_the_binary_with_the_agents_path() {
        let u = unit(Path::new("/home/a/.local/bin/mau-host"), "/home/a", false).unwrap();
        assert!(u.contains("\nExecStart=\"/home/a/.local/bin/mau-host\"\n"));
        assert!(u.contains("\nEnvironment=\"PATH=/home/a/.local/bin:/home/a/.cargo/bin:"));
        assert!(u.contains("\nEnvironment=MAU_LANG=en\n"));
        assert!(u.contains("\nRestart=always\n"));
        assert!(u.contains("\nWantedBy=default.target\n"));
        assert!(unit(Path::new("/x"), "/h", true).unwrap().contains("\nEnvironment=MAU_LANG=ru\n"));
    }

    #[test]
    fn unit_paths_stay_one_value() {
        let u = unit(Path::new("/home/a b/100%/$HOME/mau-host"), "/home/a b", false).unwrap();
        assert!(u.contains("\nExecStart=\"/home/a b/100%%/$$HOME/mau-host\"\n"));
        assert!(u.contains("\nEnvironment=\"PATH=/home/a b/.local/bin:"));
        assert!(unit(Path::new("/x\nExecStartPre=/bin/x"), "/h", false).is_err());
    }
}
