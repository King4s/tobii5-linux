//! Zero-dependency `config.toml` loader and localhost UDP runtime control (`tobii5d ctl`).

use crate::{DriverError, Result};
use serde::Serialize;
use std::fs;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_CTL_ADDR: &str = "127.0.0.1:4244";

/// Persistent user configuration loaded from `config.toml` (CLI flags override file values).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileConfig {
    pub profile: Option<String>,
    pub bridge: Option<SocketAddr>,
    pub opentrack: Option<SocketAddr>,
    pub ctl_addr: Option<SocketAddr>,
    pub head_weight: Option<f64>,
    pub gaze_weight: Option<f64>,
    pub gaze_yaw_deg: Option<f64>,
    pub gaze_pitch_deg: Option<f64>,
    pub deadzone: Option<f64>,
    pub min_cutoff: Option<f64>,
    pub beta: Option<f64>,
    pub auto_center: Option<bool>,
    pub reconnect: Option<bool>,
    pub invert_yaw: Option<bool>,
    pub invert_pitch: Option<bool>,
    pub invert_roll: Option<bool>,
    pub keep_awake: Option<bool>,
    pub away_timeout_secs: Option<u64>,
    pub pause_leds_on_pause: Option<bool>,
    pub presence_only: Option<bool>,
}

/// Default platform config path (`~/.config/tobii5/config.toml` or `%APPDATA%\tobii5\config.toml`).
pub fn default_config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("tobii5").join("config.toml");
        }
    }
    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("tobii5").join("config.toml");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".config").join("tobii5").join("config.toml");
        }
    }
    PathBuf::from(".tobii5").join("config.toml")
}

/// Default template written by `tobii5d config init`.
pub const DEFAULT_CONFIG_TOML: &str = r#"# tobii5d configuration file
# CLI flags always override values set here.

# profile = "default"
bridge = "127.0.0.1:4243"
# opentrack = "127.0.0.1:4242"
ctl_addr = "127.0.0.1:4244"

head_weight = 0.75
gaze_weight = 0.25
gaze_yaw_deg = 35.0
gaze_pitch_deg = 25.0
deadzone = 0.06
min_cutoff = 1.2
beta = 0.02
auto_center = true
reconnect = true

invert_yaw = false
invert_pitch = false
invert_roll = false

# Screen keep-awake via Tobii User Presence stream (0x1770)
keep_awake = false
away_timeout_secs = 10
pause_leds_on_pause = true
presence_only = false
"#;

fn strip_quotes(s: &str) -> &str {
    let t = s.trim();
    if let Some(inner) = t.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        inner
    } else if let Some(inner) = t.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        inner
    } else {
        t
    }
}

/// Parse a flat `key = value` TOML subset (ignores blank lines, `#` comments, and `[sections]`).
pub fn parse_config_toml(content: &str) -> Result<FileConfig> {
    let mut cfg = FileConfig::default();
    for (lineno, raw_line) in content.lines().enumerate() {
        let no_comment = raw_line.split('#').next().unwrap_or("").trim();
        if no_comment.is_empty() || (no_comment.starts_with('[') && no_comment.ends_with(']')) {
            continue;
        }
        let Some((k, v_raw)) = no_comment.split_once('=') else {
            return Err(DriverError::Protocol(format!(
                "config.toml line {}: expected key = value",
                lineno + 1
            )));
        };
        let key = k.trim();
        let val = strip_quotes(v_raw);
        let parse_bool = |s: &str| -> Result<bool> {
            match s {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => Err(DriverError::Protocol(format!(
                    "config.toml line {}: invalid bool '{s}'",
                    lineno + 1
                ))),
            }
        };
        let parse_f64 = |s: &str| -> Result<f64> {
            s.parse::<f64>().map_err(|_| {
                DriverError::Protocol(format!("config.toml line {}: invalid float '{s}'", lineno + 1))
            })
        };
        let parse_u64 = |s: &str| -> Result<u64> {
            s.parse::<u64>().map_err(|_| {
                DriverError::Protocol(format!("config.toml line {}: invalid integer '{s}'", lineno + 1))
            })
        };
        let parse_addr = |s: &str| -> Result<SocketAddr> {
            s.parse::<SocketAddr>().map_err(|_| {
                DriverError::Protocol(format!(
                    "config.toml line {}: invalid socket address '{s}'",
                    lineno + 1
                ))
            })
        };

        match key {
            "profile" => cfg.profile = Some(val.to_string()),
            "bridge" => cfg.bridge = Some(parse_addr(val)?),
            "opentrack" => cfg.opentrack = Some(parse_addr(val)?),
            "ctl_addr" => cfg.ctl_addr = Some(parse_addr(val)?),
            "head_weight" => cfg.head_weight = Some(parse_f64(val)?),
            "gaze_weight" => cfg.gaze_weight = Some(parse_f64(val)?),
            "gaze_yaw_deg" => cfg.gaze_yaw_deg = Some(parse_f64(val)?),
            "gaze_pitch_deg" => cfg.gaze_pitch_deg = Some(parse_f64(val)?),
            "deadzone" => cfg.deadzone = Some(parse_f64(val)?),
            "min_cutoff" => cfg.min_cutoff = Some(parse_f64(val)?),
            "beta" => cfg.beta = Some(parse_f64(val)?),
            "auto_center" => cfg.auto_center = Some(parse_bool(val)?),
            "reconnect" => cfg.reconnect = Some(parse_bool(val)?),
            "invert_yaw" => cfg.invert_yaw = Some(parse_bool(val)?),
            "invert_pitch" => cfg.invert_pitch = Some(parse_bool(val)?),
            "invert_roll" => cfg.invert_roll = Some(parse_bool(val)?),
            "keep_awake" => cfg.keep_awake = Some(parse_bool(val)?),
            "away_timeout_secs" => cfg.away_timeout_secs = Some(parse_u64(val)?),
            "pause_leds_on_pause" => cfg.pause_leds_on_pause = Some(parse_bool(val)?),
            "presence_only" => cfg.presence_only = Some(parse_bool(val)?),
            _ => {}
        }
    }
    Ok(cfg)
}

/// Load `config.toml` if present; missing default file yields `FileConfig::default()`.
pub fn load_file_config(path: Option<&Path>) -> Result<FileConfig> {
    let target = path
        .map(PathBuf::from)
        .unwrap_or_else(default_config_path);
    if !target.exists() {
        if path.is_some() {
            return Err(DriverError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("config file not found: {}", target.display()),
            )));
        }
        return Ok(FileConfig::default());
    }
    let text = fs::read_to_string(&target)?;
    parse_config_toml(&text)
}

/// Write `DEFAULT_CONFIG_TOML` to `path`, creating parent directories.
pub fn write_default_config(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, DEFAULT_CONFIG_TOML)?;
    Ok(())
}

/// Commands accepted by the daemon's localhost UDP control socket (`tobii5d ctl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtlCommand {
    Recenter,
    Pause,
    Resume,
    TogglePause,
    KeepAwake(bool),
    SuspendUsb,
    ResumeUsb,
    Status,
}

impl CtlCommand {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "recenter" => Some(Self::Recenter),
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            "toggle-pause" | "toggle_pause" | "toggle" => Some(Self::TogglePause),
            "keep-awake-on" | "keep_awake_on" | "awake-on" => Some(Self::KeepAwake(true)),
            "keep-awake-off" | "keep_awake_off" | "awake-off" => Some(Self::KeepAwake(false)),
            "suspend-usb" | "suspend_usb" => Some(Self::SuspendUsb),
            "resume-usb" | "resume_usb" => Some(Self::ResumeUsb),
            "status" => Some(Self::Status),
            _ => None,
        }
    }
}

/// Runtime status returned by `tobii5d ctl status`.
#[derive(Debug, Clone, Serialize)]
pub struct CtlStatus {
    pub connected: bool,
    pub paused: bool,
    pub usb_suspended: bool,
    pub present: bool,
    pub keep_awake_enabled: bool,
    pub screen_awake_held: bool,
    pub away_secs: u64,
}

/// Non-blocking localhost UDP control server inside `tobii5d stream`.
pub struct CtlServer {
    socket: UdpSocket,
}

impl CtlServer {
    pub fn bind(addr: SocketAddr) -> Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(Self { socket })
    }

    pub fn poll(&self) -> Option<(CtlCommand, SocketAddr)> {
        let mut buf = [0u8; 256];
        let (len, from) = self.socket.recv_from(&mut buf).ok()?;
        let text = std::str::from_utf8(&buf[..len]).ok()?;
        let cmd = CtlCommand::parse(text)?;
        Some((cmd, from))
    }

    pub fn reply(&self, to: SocketAddr, value: &serde_json::Value) {
        if let Ok(bytes) = serde_json::to_vec(value) {
            let _ = self.socket.send_to(&bytes, to);
        }
    }
}

/// Send one control command to a running `tobii5d` instance and wait up to 2s for its JSON reply.
pub fn send_ctl_command(addr: SocketAddr, cmd: &str) -> Result<String> {
    if CtlCommand::parse(cmd).is_none() {
        return Err(DriverError::Protocol(format!(
            "unknown control command '{cmd}' (expected: recenter, pause, resume, toggle-pause, keep-awake-on, keep-awake-off, suspend-usb, resume-usb, status)"
        )));
    }
    let sock = UdpSocket::bind("127.0.0.1:0")?;
    sock.set_read_timeout(Some(Duration::from_secs(2)))?;
    sock.send_to(cmd.trim().as_bytes(), addr)?;
    let mut buf = [0u8; 2048];
    let (len, _) = sock.recv_from(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf[..len]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_config_toml_and_ctl_commands() {
        let cfg = parse_config_toml(DEFAULT_CONFIG_TOML).unwrap();
        assert_eq!(cfg.bridge, Some("127.0.0.1:4243".parse().unwrap()));
        assert_eq!(cfg.ctl_addr, Some("127.0.0.1:4244".parse().unwrap()));
        assert_eq!(cfg.deadzone, Some(0.06));
        assert_eq!(cfg.invert_yaw, Some(false));
        assert_eq!(cfg.keep_awake, Some(false));
        assert_eq!(cfg.away_timeout_secs, Some(10));
        assert_eq!(cfg.pause_leds_on_pause, Some(true));

        assert_eq!(CtlCommand::parse("recenter"), Some(CtlCommand::Recenter));
        assert_eq!(CtlCommand::parse("toggle-pause"), Some(CtlCommand::TogglePause));
        assert_eq!(CtlCommand::parse("keep-awake-on"), Some(CtlCommand::KeepAwake(true)));
        assert_eq!(CtlCommand::parse("suspend-usb"), Some(CtlCommand::SuspendUsb));
        assert_eq!(CtlCommand::parse("invalid"), None);
    }

    #[test]
    fn ctl_server_roundtrip() {
        let server = CtlServer::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = server.socket.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some((cmd, from)) = server.poll() {
                    assert_eq!(cmd, CtlCommand::Status);
                    server.reply(from, &serde_json::json!({"ok": true, "paused": false}));
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let resp = send_ctl_command(addr, "status").unwrap();
        handle.join().unwrap();
        assert!(resp.contains("\"ok\":true"));
    }
}
