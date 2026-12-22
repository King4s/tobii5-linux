//! CLI handlers for `tobii5d display`, `tobii5d calibrate`, and `tobii5d profile`.

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use serde::Deserialize;
use std::io::{self, BufRead, Write};
use std::time::Duration;
use tobii5_linux::calibration::{
    calculate_display_area, calibration_points, display_area_dimensions_mm, list_profiles,
    load_profile_blob, profiles_dir, save_profile_blob, EyeMask, IS5_DEFAULT_BOTTOM_OFFSET_MM,
    IS5_DEFAULT_TILT_DEG,
};
use tobii5_linux::commands::{DisplayArea, TobiiClient};
use tobii5_linux::ttp::Vec3;

#[derive(Subcommand, Debug)]
pub enum DisplayAction {
    /// Read the active physical display area and mounting geometry from the tracker.
    Get {
        /// Output JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Write physical display geometry (mm) to the tracker and read it back to confirm.
    Set {
        /// Screen active width in millimeters.
        #[arg(long)]
        width_mm: Option<f64>,
        /// Screen active height in millimeters.
        #[arg(long)]
        height_mm: Option<f64>,
        /// Horizontal offset from tracker center to screen center in millimeters.
        #[arg(long, default_value_t = 0.0)]
        offset_x_mm: f64,
        /// Vertical offset from tracker origin to bottom of active display area in millimeters.
        #[arg(long, default_value_t = IS5_DEFAULT_BOTTOM_OFFSET_MM)]
        bottom_mm: f64,
        /// Tracker tilt relative to display plane in degrees.
        #[arg(long, default_value_t = IS5_DEFAULT_TILT_DEG)]
        tilt_deg: f64,
        /// Explicit 3D corners as "tlx,tly,tlz;trx,try,trz;blx,bly,blz" (mm).
        #[arg(long)]
        corners: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ProfileAction {
    /// Retrieve the active calibration blob from the tracker and save it to disk.
    Save {
        /// Profile name (ASCII letters, digits, '-' or '_').
        name: String,
    },
    /// Apply a saved calibration profile blob from disk to the tracker.
    Apply {
        /// Profile name to load and apply.
        name: String,
    },
    /// Clear the active calibration stored on the tracker.
    Clear,
    /// List saved calibration profiles stored on disk.
    List,
}

#[derive(Args, Debug)]
pub struct CalibrateArgs {
    /// Number of calibration stimulus points (5, 6, 7, or 9).
    #[arg(long, default_value_t = 7)]
    pub points: usize,

    /// Use per-eye calibration opcodes (1011/1032/1071) instead of standard 2D (1010/1030/1070).
    #[arg(long)]
    pub per_eye: bool,

    /// Fixation dwell time per point in milliseconds (CLI mode).
    #[arg(long, default_value_t = 1200)]
    pub delay_ms: u64,

    /// Profile name to save after calibration succeeds.
    #[arg(long, default_value = "default")]
    pub save: String,

    /// Skip saving the resulting calibration profile to disk.
    #[arg(long)]
    pub no_save: bool,

    /// Run headless line-delimited JSON-RPC over stdin/stdout (used by GUI wizard).
    #[arg(long)]
    pub json_rpc: bool,
}

/// Ensures `calibration_stop` is sent if a session exits early while calibrating.
struct CalibrationGuard<'a> {
    client: &'a mut TobiiClient,
    active: bool,
}

impl<'a> CalibrationGuard<'a> {
    fn new(client: &'a mut TobiiClient) -> Self {
        Self {
            client,
            active: false,
        }
    }

    fn stop(&mut self) -> tobii5_linux::Result<()> {
        if self.active {
            self.active = false;
            self.client.calibration_stop()?;
        }
        Ok(())
    }
}

impl Drop for CalibrationGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.client.calibration_stop();
            self.active = false;
        }
    }
}

fn parse_corners(raw: &str) -> Result<DisplayArea> {
    let parts: Vec<&str> = raw.split(';').collect();
    if parts.len() != 3 {
        anyhow::bail!("--corners expects 'tlx,tly,tlz;trx,try,trz;blx,bly,blz'");
    }
    let parse_vec = |s: &str| -> Result<Vec3> {
        let nums: Vec<f64> = s
            .split(',')
            .map(|t| t.trim().parse::<f64>().context("invalid corner float"))
            .collect::<Result<_>>()?;
        if nums.len() != 3 {
            anyhow::bail!("each corner must have exactly 3 comma-separated floats");
        }
        Ok(Vec3 {
            x: nums[0],
            y: nums[1],
            z: nums[2],
        })
    };
    Ok(DisplayArea {
        top_left: parse_vec(parts[0])?,
        top_right: parse_vec(parts[1])?,
        bottom_left: parse_vec(parts[2])?,
    })
}

pub fn cmd_display(pid: Option<u16>, serial: Option<&str>, action: DisplayAction) -> Result<()> {
    let mut client = TobiiClient::connect(pid, serial)?;
    match action {
        DisplayAction::Get { json } => {
            let area = client.get_display_area()?;
            let (width_mm, height_mm) = display_area_dimensions_mm(&area);
            let mounting = client.get_geometry_mounting().ok();
            if json {
                let out = serde_json::json!({
                    "display_area": area,
                    "width_mm": width_mm,
                    "height_mm": height_mm,
                    "geometry_mounting": mounting,
                });
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "Display Area mm:  TL=({:.2},{:.2},{:.2}) TR=({:.2},{:.2},{:.2}) BL=({:.2},{:.2},{:.2})",
                    area.top_left.x, area.top_left.y, area.top_left.z,
                    area.top_right.x, area.top_right.y, area.top_right.z,
                    area.bottom_left.x, area.bottom_left.y, area.bottom_left.z,
                );
                println!("Derived Size:     {width_mm:.1} x {height_mm:.1} mm");
                if let Some(m) = mounting {
                    println!(
                        "Mounting Vectors: lower=({:.2},{:.2},{:.2}) upper=({:.2},{:.2},{:.2}) mm",
                        m.lower.x, m.lower.y, m.lower.z, m.upper.x, m.upper.y, m.upper.z
                    );
                }
            }
        }
        DisplayAction::Set {
            width_mm,
            height_mm,
            offset_x_mm,
            bottom_mm,
            tilt_deg,
            corners,
        } => {
            let target = if let Some(raw) = corners {
                parse_corners(&raw)?
            } else {
                let w = width_mm.context("provide --width-mm and --height-mm (or --corners)")?;
                let h = height_mm.context("provide --height-mm along with --width-mm")?;
                calculate_display_area(w, h, offset_x_mm, bottom_mm, tilt_deg)
            };
            client.set_display_area(&target)?;
            let actual = client.get_display_area()?;
            let (aw, ah) = display_area_dimensions_mm(&actual);
            println!(
                "Display area updated and verified: {aw:.1} x {ah:.1} mm (TL=({:.1},{:.1},{:.1}) TR=({:.1},{:.1},{:.1}) BL=({:.1},{:.1},{:.1}))",
                actual.top_left.x, actual.top_left.y, actual.top_left.z,
                actual.top_right.x, actual.top_right.y, actual.top_right.z,
                actual.bottom_left.x, actual.bottom_left.y, actual.bottom_left.z,
            );
        }
    }
    client.close()?;
    Ok(())
}

pub fn cmd_profile(pid: Option<u16>, serial: Option<&str>, action: ProfileAction) -> Result<()> {
    match action {
        ProfileAction::List => {
            let items = list_profiles()?;
            if items.is_empty() {
                println!("No saved calibration profiles in {}", profiles_dir().display());
            } else {
                println!("Saved profiles ({}):", profiles_dir().display());
                for (name, len) in items {
                    println!("  {name:<24} {len} bytes");
                }
            }
            Ok(())
        }
        ProfileAction::Save { name } => {
            let mut client = TobiiClient::connect(pid, serial)?;
            let blob = client.calibration_retrieve()?;
            let path = save_profile_blob(&name, &blob)?;
            client.close()?;
            println!("Saved calibration profile '{}' ({} bytes) to {}", name, blob.len(), path.display());
            Ok(())
        }
        ProfileAction::Apply { name } => {
            let blob = load_profile_blob(&name)
                .with_context(|| format!("failed to load calibration profile '{name}'"))?;
            let mut client = TobiiClient::connect(pid, serial)?;
            client.calibration_apply(&blob)?;
            client.close()?;
            println!("Applied calibration profile '{}' ({} bytes).", name, blob.len());
            Ok(())
        }
        ProfileAction::Clear => {
            let mut client = TobiiClient::connect(pid, serial)?;
            let mut guard = CalibrationGuard::new(&mut client);
            guard.client.calibration_start()?;
            guard.active = true;
            guard.client.calibration_clear()?;
            guard.stop()?;
            drop(guard);
            client.close()?;
            println!("Cleared active calibration on tracker.");
            Ok(())
        }
    }
}

#[derive(Deserialize, Debug)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum RpcRequest {
    Start { #[serde(default)] per_eye: bool },
    Clear,
    Collect { x: f64, y: f64, #[serde(default)] per_eye: bool },
    Discard { x: f64, y: f64 },
    Compute { #[serde(default)] per_eye: bool },
    Stop,
    Save { name: String },
    Quit,
}

fn emit_rpc(val: serde_json::Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{val}")?;
    out.flush()?;
    Ok(())
}

fn run_json_rpc(client: &mut TobiiClient) -> Result<()> {
    let mut guard = CalibrationGuard::new(client);
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let req: RpcRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                emit_rpc(serde_json::json!({"ok": false, "error": format!("invalid request: {e}")}))?;
                continue;
            }
        };
        let resp = match req {
            RpcRequest::Start { per_eye } => {
                let res = if per_eye {
                    guard.client.calibration_start_per_eye(EyeMask::Both)
                } else {
                    guard.client.calibration_start()
                };
                if res.is_ok() {
                    guard.active = true;
                }
                res.map(|()| serde_json::json!({"ok": true}))
            }
            RpcRequest::Clear => guard
                .client
                .calibration_clear()
                .map(|()| serde_json::json!({"ok": true})),
            RpcRequest::Collect { x, y, per_eye } => {
                if per_eye {
                    guard
                        .client
                        .calibration_add_point_per_eye(x, y, EyeMask::Both)
                        .map(|mask| serde_json::json!({"ok": true, "eyes_mask": mask}))
                } else {
                    guard
                        .client
                        .calibration_collect_data_2d(x, y)
                        .map(|()| serde_json::json!({"ok": true}))
                }
            }
            RpcRequest::Discard { x, y } => guard
                .client
                .calibration_discard_data_2d(x, y)
                .map(|()| serde_json::json!({"ok": true})),
            RpcRequest::Compute { per_eye } => {
                if per_eye {
                    guard
                        .client
                        .calibration_compute_and_apply_per_eye()
                        .map(|mask| serde_json::json!({"ok": true, "eyes_mask": mask}))
                } else {
                    guard
                        .client
                        .calibration_compute_and_apply()
                        .map(|()| serde_json::json!({"ok": true}))
                }
            }
            RpcRequest::Stop => guard.stop().map(|()| serde_json::json!({"ok": true})),
            RpcRequest::Save { name } => guard.client.calibration_retrieve().and_then(|blob| {
                let path = save_profile_blob(&name, &blob)?;
                Ok(serde_json::json!({
                    "ok": true,
                    "bytes": blob.len(),
                    "path": path.display().to_string(),
                }))
            }),
            RpcRequest::Quit => {
                let _ = guard.stop();
                emit_rpc(serde_json::json!({"ok": true}))?;
                break;
            }
        };
        match resp {
            Ok(v) => emit_rpc(v)?,
            Err(e) => emit_rpc(serde_json::json!({"ok": false, "error": e.to_string()}))?,
        }
    }
    let _ = guard.stop();
    Ok(())
}

pub fn cmd_calibrate(pid: Option<u16>, serial: Option<&str>, args: CalibrateArgs) -> Result<()> {
    let mut client = TobiiClient::connect(pid, serial)?;
    if args.json_rpc {
        let res = run_json_rpc(&mut client);
        let _ = client.close();
        return res;
    }

    let pts = calibration_points(args.points);
    let mut guard = CalibrationGuard::new(&mut client);
    if args.per_eye {
        guard.client.calibration_start_per_eye(EyeMask::Both)?;
    } else {
        guard.client.calibration_start()?;
    }
    guard.active = true;
    guard.client.calibration_clear()?;

    for (idx, &(x, y)) in pts.iter().enumerate() {
        eprintln!(
            "[{}/{}] Look at normalized point ({:.2}, {:.2})...",
            idx + 1,
            pts.len(),
            x,
            y
        );
        std::thread::sleep(Duration::from_millis(args.delay_ms));
        if args.per_eye {
            let mask = guard.client.calibration_add_point_per_eye(x, y, EyeMask::Both)?;
            eprintln!("  collected (eyes_mask={mask})");
        } else {
            guard.client.calibration_collect_data_2d(x, y)?;
            eprintln!("  collected");
        }
    }

    eprintln!("Computing and applying calibration...");
    if args.per_eye {
        let mask = guard.client.calibration_compute_and_apply_per_eye()?;
        eprintln!("Applied (eyes_mask={mask})");
    } else {
        guard.client.calibration_compute_and_apply()?;
        eprintln!("Applied.");
    }
    guard.stop()?;
    drop(guard);

    if !args.no_save {
        let blob = client.calibration_retrieve()?;
        let path = save_profile_blob(&args.save, &blob)?;
        eprintln!("Saved profile '{}' ({} bytes) to {}", args.save, blob.len(), path.display());
    }

    client.close()?;
    Ok(())
}

#[derive(Subcommand, Debug)]
pub enum PowerAction {
    /// Pause tracking and IR emitters (opcode 3100 = 1).
    Pause,
    /// Resume tracking and IR emitters (opcode 3100 = 0).
    Resume,
    /// Activate tracker power-save mode (opcode 3000).
    Sleep,
    /// Deactivate tracker power-save mode (opcode 3010).
    Wake,
    /// Read or set low-blink IR mode (opcodes 1920 / 1930): get | on | off.
    Lowblink {
        #[arg(default_value = "get")]
        state: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// Print the default config.toml path.
    Path,
    /// Write a commented default config.toml template.
    Init {
        /// Overwrite an existing config.toml file.
        #[arg(long)]
        force: bool,
    },
    /// Show parsed settings from config.toml.
    Show,
}

pub fn cmd_power(pid: Option<u16>, serial: Option<&str>, action: PowerAction) -> Result<()> {
    let mut client = TobiiClient::connect(pid, serial)?;
    match action {
        PowerAction::Pause => {
            client.pause_device()?;
            println!("Tracker paused (IR emitters off).");
        }
        PowerAction::Resume => {
            client.resume_device()?;
            println!("Tracker resumed.");
        }
        PowerAction::Sleep => {
            client.power_save_activate()?;
            println!("Power-save mode activated.");
        }
        PowerAction::Wake => {
            client.power_save_deactivate()?;
            println!("Power-save mode deactivated.");
        }
        PowerAction::Lowblink { state } => match state.trim().to_ascii_lowercase().as_str() {
            "get" => {
                let on = client.get_lowblink_mode()?;
                println!("Low-blink mode: {}", if on { "on" } else { "off" });
            }
            "on" | "1" | "true" => {
                client.set_lowblink_mode(true)?;
                println!("Low-blink mode set to on.");
            }
            "off" | "0" | "false" => {
                client.set_lowblink_mode(false)?;
                println!("Low-blink mode set to off.");
            }
            other => anyhow::bail!("invalid lowblink state '{other}' (expected: get, on, off)"),
        },
    }
    client.close()?;
    Ok(())
}

pub fn cmd_config(action: ConfigAction) -> Result<()> {
    let path = tobii5_linux::config::default_config_path();
    match action {
        ConfigAction::Path => println!("{}", path.display()),
        ConfigAction::Init { force } => {
            if path.exists() && !force {
                anyhow::bail!("{} already exists (pass --force to overwrite)", path.display());
            }
            tobii5_linux::config::write_default_config(&path)?;
            println!("Wrote default config to {}", path.display());
        }
        ConfigAction::Show => {
            if path.exists() {
                print!("{}", std::fs::read_to_string(&path)?);
            } else {
                println!("No config file at {} (run `tobii5d config init`).", path.display());
            }
        }
    }
    Ok(())
}

pub fn cmd_ctl(addr: std::net::SocketAddr, command: &str) -> Result<()> {
    let resp = tobii5_linux::config::send_ctl_command(addr, command)?;
    println!("{resp}");
    Ok(())
}
