//! Opens the person's browser when no browser is connected and it is not running,
//! so a tool call does not fail just because the browser was closed.
//!
//! EFFERENT_LAUNCH controls it: unset uses Google Chrome, `off` (or `0`, `false`,
//! `no`) turns it off, and anything else is the path of the browser to start.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Why no browser was launched, for the error the tool returns.
pub enum Skipped {
    Off,
    Running(String),
    NotFound,
    Failed(String),
}

fn target() -> Result<PathBuf, Skipped> {
    match std::env::var("EFFERENT_LAUNCH") {
        Ok(v) if ["off", "0", "false", "no"].contains(&v.trim().to_lowercase().as_str()) => Err(Skipped::Off),
        Ok(v) if !v.trim().is_empty() => Ok(PathBuf::from(v.trim())),
        _ => chrome().ok_or(Skipped::NotFound),
    }
}

#[cfg(windows)]
fn chrome() -> Option<PathBuf> {
    let tail = r"Google\Chrome\Application\chrome.exe";
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|base| PathBuf::from(base).join(tail))
        .find(|p| p.is_file())
}

#[cfg(target_os = "macos")]
fn chrome() -> Option<PathBuf> {
    let p = PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    p.is_file().then_some(p)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn chrome() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]
        .iter()
        .flat_map(|n| std::env::split_paths(&path).map(move |d| d.join(n)))
        .find(|p| p.is_file())
}

/// Whether a process with this executable's file name is running.
#[cfg(windows)]
fn running(exe: &str) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {exe}"), "/NH", "/FO", "CSV"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(&format!("\"{}\"", exe.to_lowercase())))
        .unwrap_or(false)
}

#[cfg(unix)]
fn running(exe: &str) -> bool {
    Command::new("pgrep").args(["-x", exe]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// Starts the browser detached from this server, so it outlives it and never
/// touches the MCP stdio pipes.
fn spawn(path: &PathBuf) -> std::io::Result<()> {
    let mut cmd = Command::new(path);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // Break away from the MCP client's job object when it allows that, so closing
        // Claude does not close the browser; fall back when it does not.
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
        if cmd.spawn().is_ok() {
            return Ok(());
        }
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn().map(|_| ())
}

/// Launches the browser unless it is off, already running, or was launched in
/// the last 30 s (several tool calls may arrive at once).
pub fn start() -> Result<(), Skipped> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let path = target()?;
    let mut last = LAST.lock().unwrap();
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
        return Ok(());
    }
    let exe = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    if !exe.is_empty() && running(&exe) {
        return Err(Skipped::Running(exe));
    }
    spawn(&path).map_err(|e| Skipped::Failed(format!("{}: {e}", path.display())))?;
    *last = Some(Instant::now());
    Ok(())
}
