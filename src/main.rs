//! `tobii5d` CLI and user-space driver daemon for Tobii Eye Tracker 5 on Linux.

mod cli_calibrate;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use cli_calibrate::{
    cmd_calibrate, cmd_config, cmd_ctl, cmd_display, cmd_power, cmd_profile, CalibrateArgs,
    ConfigAction, DisplayAction, PowerAction, ProfileAction,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tobii5_linux::commands::TobiiClient;
use tobii5_linux::config::{load_file_config, CtlCommand, CtlServer, CtlStatus, DEFAULT_CTL_ADDR};
use tobii5_linux::outputs::{JsonStdoutSink, OpenTrackConfig, OpenTrackUdpSink};
use tobii5_linux::power::KeepAwakeController;
use tobii5_linux::streams::{
    decode_stream_packet, TrackerEvent, STREAM_GAZE, STREAM_NOTIFY, STREAM_USER_PRESENCE,
};
use tobii5_linux::ttp::MessageType;
use tobii5_linux::usb::probe_devices;
use tobii5_linux::DriverError;

#[derive(Parser, Debug)]
#[command(name = "tobii5d", version, about = "Tobii Eye Tracker 5 user-space USB driver daemon")]
struct Cli {
    /// USB Product ID in hex (e.g. 0x0313). Defaults to any known Tobii EyeChip PID.
    #[arg(long, value_parser = parse_hex_u16, global = true)]
    pid: Option<u16>,

    /// Optional USB serial number filter.
    #[arg(long, global = true)]
    serial: Option<String>,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
#[allow(clippy::large_enum_variant)]
enum Command {
    /// List attached Tobii USB devices (read-only descriptor enumeration).
    Probe {
        /// Output JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Open tracker, run SCP/TTP/PPU handshake, and print device/display/frequency info.
    Info {
        #[arg(long)]
        json: bool,
    },
    /// Read or write physical display area geometry (mm) on the tracker.
    Display {
        #[command(subcommand)]
        action: DisplayAction,
    },
    /// Run eye calibration on the tracker (interactive CLI or --json-rpc for GUI wizard).
    Calibrate(CalibrateArgs),
    /// Manage saved calibration profile blobs on disk (~/.config/tobii5/profiles).
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// Control tracker power state, IR emitters, and low-blink mode.
    Power {
        #[command(subcommand)]
        action: PowerAction,
    },
    /// Send a runtime control command to a running `tobii5d stream` instance.
    Ctl {
        /// Control UDP address of the running daemon.
        #[arg(long, default_value = DEFAULT_CTL_ADDR)]
        addr: SocketAddr,
        /// Command: recenter | pause | resume | toggle-pause | keep-awake-on | keep-awake-off | suspend-usb | resume-usb | status.
        command: String,
    },
    /// Inspect or initialize the persistent config.toml file.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Stream gaze/head-pose telemetry to stdout, Unix socket, and/or OpenTrack UDP.
    Stream {
        /// Optional path to config.toml (defaults to ~/.config/tobii5/config.toml if present).
        #[arg(long)]
        config: Option<PathBuf>,

        /// Optional saved calibration profile name to apply upon connecting.
        #[arg(long)]
        profile: Option<String>,

        /// Comma-separated TTP stream IDs (hex 0x500 or decimal 1280).
        #[arg(long, default_value = "0x0500,0x0504,0x1770")]
        streams: String,

        /// Requested global output frequency in Hz via opcode 1620 (best-effort).
        #[arg(long)]
        freq: Option<f32>,

        /// Forward 6DoF poses as 48-byte LE OpenTrack UDP packets (e.g. 127.0.0.1:4242).
        #[arg(long)]
        opentrack: Option<SocketAddr>,

        /// Emit 96-byte TB5B bridge UDP packets for liblinuxtrack.so.0 / tobii_gameintegration_x64.dll.
        #[arg(long)]
        bridge: Option<SocketAddr>,

        /// Localhost UDP address for runtime control (`tobii5d ctl`).
        #[arg(long)]
        ctl: Option<SocketAddr>,

        /// Disable the localhost UDP control server.
        #[arg(long)]
        no_ctl: bool,

        /// Weight assigned to head yaw/pitch when blending with gaze.
        #[arg(long)]
        head_weight: Option<f64>,

        /// Weight assigned to gaze yaw/pitch when blending with head pose.
        #[arg(long)]
        gaze_weight: Option<f64>,

        /// Horizontal full-span yaw range in degrees for gaze->6DoF mapping.
        #[arg(long)]
        gaze_yaw_deg: Option<f64>,

        /// Vertical full-span pitch range in degrees for gaze->6DoF mapping.
        #[arg(long)]
        gaze_pitch_deg: Option<f64>,

        /// Normalized radial gaze deadzone (0.0..0.99).
        #[arg(long)]
        deadzone: Option<f64>,

        /// One-Euro filter minimum cutoff frequency in Hz (lower = calmer at rest).
        #[arg(long)]
        min_cutoff: Option<f64>,

        /// One-Euro filter speed coefficient (higher = faster response to turns).
        #[arg(long)]
        beta: Option<f64>,

        /// Zero OpenTrack output on the first valid pose received.
        #[arg(long)]
        auto_center: bool,

        /// Automatically reconnect every 2s if USB disconnects or fails to open.
        #[arg(long)]
        reconnect: bool,

        /// Invert output yaw axis.
        #[arg(long)]
        invert_yaw: bool,

        /// Invert output pitch axis.
        #[arg(long)]
        invert_pitch: bool,

        /// Invert output roll axis.
        #[arg(long)]
        invert_roll: bool,

        /// Keep the display awake while user presence (0x1770) is detected.
        #[arg(long)]
        keep_awake: bool,

        /// Seconds after user leaves before releasing screen keep-awake assertion.
        #[arg(long)]
        away_timeout: Option<u64>,

        /// Subscribe only to presence streams (0x0504, 0x1770) for minimal CPU usage.
        #[arg(long)]
        presence_only: bool,

        /// Pause tracker IR emitters when paused via `tobii5d ctl pause`.
        #[arg(long)]
        pause_leds: bool,

        /// Print NDJSON events to stdout.
        #[arg(long)]
        json: bool,

        /// Broadcast NDJSON events over a UNIX domain socket path (Linux/macOS).
        #[arg(long)]
        unix_socket: Option<PathBuf>,

        /// Include raw TLV column maps in decoded Gaze/HeadPose events.
        #[arg(long)]
        raw: bool,
    },
}

fn parse_hex_u16(s: &str) -> std::result::Result<u16, String> {
    let trimmed = s.trim();
    if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        u16::from_str_radix(hex, 16).map_err(|e| e.to_string())
    } else {
        trimmed.parse::<u16>().map_err(|e| e.to_string())
    }
}

fn parse_stream_list(s: &str) -> Vec<u32> {
    s.split(',')
        .filter_map(|tok| {
            let t = tok.trim();
            if t.is_empty() {
                None
            } else if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                u32::from_str_radix(h, 16).ok()
            } else {
                t.parse::<u32>().ok()
            }
        })
        .collect()
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();

    match cli.cmd {
        Command::Probe { json } => cmd_probe(json),
        Command::Info { json } => cmd_info(cli.pid, cli.serial.as_deref(), json),
        Command::Display { action } => cmd_display(cli.pid, cli.serial.as_deref(), action),
        Command::Calibrate(args) => cmd_calibrate(cli.pid, cli.serial.as_deref(), args),
        Command::Profile { action } => cmd_profile(cli.pid, cli.serial.as_deref(), action),
        Command::Power { action } => cmd_power(cli.pid, cli.serial.as_deref(), action),
        Command::Ctl { addr, command } => cmd_ctl(addr, &command),
        Command::Config { action } => cmd_config(action),
        Command::Stream {
            config,
            profile,
            streams,
            freq,
            opentrack,
            bridge,
            ctl,
            no_ctl,
            head_weight,
            gaze_weight,
            gaze_yaw_deg,
            gaze_pitch_deg,
            deadzone,
            min_cutoff,
            beta,
            auto_center,
            reconnect,
            invert_yaw,
            invert_pitch,
            invert_roll,
            keep_awake,
            away_timeout,
            presence_only,
            pause_leds,
            json,
            unix_socket,
            raw,
        } => {
            let fc = load_file_config(config.as_deref())?;
            let ctl_addr = if no_ctl {
                None
            } else {
                Some(ctl.or(fc.ctl_addr).unwrap_or_else(|| DEFAULT_CTL_ADDR.parse().unwrap()))
            };
            cmd_stream(StreamConfig {
                pid: cli.pid,
                serial: cli.serial,
                profile: profile.or(fc.profile),
                stream_ids: parse_stream_list(&streams),
                freq,
                opentrack: opentrack.or(fc.opentrack),
                bridge: bridge.or(fc.bridge),
                ctl_addr,
                head_weight: head_weight.or(fc.head_weight).unwrap_or(0.75),
                gaze_weight: gaze_weight.or(fc.gaze_weight).unwrap_or(0.25),
                gaze_yaw_deg: gaze_yaw_deg.or(fc.gaze_yaw_deg).unwrap_or(35.0),
                gaze_pitch_deg: gaze_pitch_deg.or(fc.gaze_pitch_deg).unwrap_or(25.0),
                deadzone: deadzone.or(fc.deadzone).unwrap_or(0.06),
                min_cutoff: min_cutoff.or(fc.min_cutoff).unwrap_or(1.2),
                beta: beta.or(fc.beta).unwrap_or(0.02),
                auto_center: auto_center || fc.auto_center.unwrap_or(false),
                reconnect: reconnect || fc.reconnect.unwrap_or(false),
                invert_yaw: invert_yaw || fc.invert_yaw.unwrap_or(false),
                invert_pitch: invert_pitch || fc.invert_pitch.unwrap_or(false),
                invert_roll: invert_roll || fc.invert_roll.unwrap_or(false),
                keep_awake: keep_awake || fc.keep_awake.unwrap_or(false),
                away_timeout_secs: away_timeout.or(fc.away_timeout_secs).unwrap_or(10),
                presence_only: presence_only || fc.presence_only.unwrap_or(false),
                pause_leds: pause_leds || fc.pause_leds_on_pause.unwrap_or(false),
                json,
                unix_socket,
                raw,
            })
        }
    }
}

fn cmd_probe(json: bool) -> Result<()> {
    let devices = probe_devices().context("USB device enumeration failed")?;
    if json {
        println!("{}", serde_json::to_string_pretty(&devices)?);
        return Ok(());
    }
    if devices.is_empty() {
        println!("No Tobii USB devices (VID 0x2104) found.");
        return Ok(());
    }
    for d in devices {
        println!(
            "VID=0x{:04x} PID=0x{:04x}  bus={}  {}",
            d.vendor_id, d.product_id, d.bus_id, d.description
        );
        if let Some(p) = &d.product {
            println!("  product:      {p}");
        }
        if let Some(s) = &d.serial_number {
            println!("  serial:       {s}");
        }
        for intf in &d.interfaces {
            println!(
                "  interface {}: class=0x{:02x} subclass=0x{:02x} protocol=0x{:02x}",
                intf.number, intf.class, intf.subclass, intf.protocol
            );
        }
    }
    Ok(())
}

fn cmd_info(pid: Option<u16>, serial: Option<&str>, json: bool) -> Result<()> {
    let mut client = TobiiClient::connect(pid, serial)?;
    let info = client.get_device_info()?;
    let display = client.get_display_area().ok();
    let trackbox = client.get_track_box().ok();
    let entries = client.enumerate_stream_entries().ok();
    let current_freq = client.get_output_frequency().ok();
    let supported_freqs = client.enumerate_output_frequencies().ok();

    if json {
        let out = serde_json::json!({
            "scp_properties": client.scp_properties(),
            "protocol_version": format!("0x{:x}", client.protocol_version()),
            "device_info": info,
            "display_area": display,
            "track_box": trackbox,
            "output_frequency_hz": current_freq,
            "supported_frequencies_hz": supported_freqs,
            "stream_types": entries,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("Serial:           {}", info.serial_number);
        println!("Model:            {}", info.model);
        println!("Generation:       {}", info.generation);
        println!("Firmware:         {}", info.firmware_version);
        println!("TTP Version:      0x{:x}", client.protocol_version());
        if let Some(hz) = current_freq {
            println!("Output Frequency: {hz:.1} Hz");
        }
        if let Some(freqs) = &supported_freqs {
            let formatted: Vec<String> = freqs.iter().map(|f| format!("{f:.1}")).collect();
            println!("Supported Hz:     {}", formatted.join(", "));
        }
        if !client.scp_properties().is_empty() {
            println!("SCP Properties:");
            for (k, v) in client.scp_properties() {
                println!("  {k} = {v}");
            }
        }
        if let Some(d) = display {
            println!(
                "Display Area mm:  TL=({:.1},{:.1},{:.1}) TR=({:.1},{:.1},{:.1}) BL=({:.1},{:.1},{:.1})",
                d.top_left.x, d.top_left.y, d.top_left.z,
                d.top_right.x, d.top_right.y, d.top_right.z,
                d.bottom_left.x, d.bottom_left.y, d.bottom_left.z,
            );
        }
        if let Some(list) = entries {
            println!("Stream Types:");
            for e in list {
                println!("  0x{:04x} ({:<4})  flags=0x{:04x}  {}", e.stream_id, e.stream_id, e.flags, e.name);
            }
        }
    }

    client.close()?;
    Ok(())
}

struct StreamConfig {
    pid: Option<u16>,
    serial: Option<String>,
    profile: Option<String>,
    stream_ids: Vec<u32>,
    freq: Option<f32>,
    opentrack: Option<SocketAddr>,
    bridge: Option<SocketAddr>,
    ctl_addr: Option<SocketAddr>,
    head_weight: f64,
    gaze_weight: f64,
    gaze_yaw_deg: f64,
    gaze_pitch_deg: f64,
    deadzone: f64,
    min_cutoff: f64,
    beta: f64,
    auto_center: bool,
    reconnect: bool,
    invert_yaw: bool,
    invert_pitch: bool,
    invert_roll: bool,
    keep_awake: bool,
    away_timeout_secs: u64,
    presence_only: bool,
    pause_leds: bool,
    json: bool,
    unix_socket: Option<PathBuf>,
    raw: bool,
}

fn status_json(
    connected: bool,
    paused: bool,
    usb_suspended: bool,
    awake: &KeepAwakeController,
) -> serde_json::Value {
    serde_json::json!(CtlStatus {
        connected,
        paused,
        usb_suspended,
        present: awake.is_present(),
        keep_awake_enabled: awake.enabled,
        screen_awake_held: awake.is_holding(),
        away_secs: awake.away_secs(),
    })
}

fn install_ctrlc_handler() -> Arc<AtomicBool> {
    let running = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&running);
    if let Err(e) = ctrlc::set_handler(move || {
        flag.store(false, Ordering::SeqCst);
    }) {
        tracing::warn!("Could not install SIGINT/SIGTERM handler: {e}");
    }
    running
}

fn cmd_stream(cfg: StreamConfig) -> Result<()> {
    let running = install_ctrlc_handler();
    let active_streams = if cfg.presence_only {
        vec![STREAM_NOTIFY, STREAM_USER_PRESENCE]
    } else if cfg.stream_ids.is_empty() {
        vec![STREAM_GAZE, STREAM_NOTIFY, STREAM_USER_PRESENCE]
    } else {
        cfg.stream_ids.clone()
    };

    let mut ot_sink = if cfg.opentrack.is_some() || cfg.bridge.is_some() {
        let target = cfg.opentrack.or(cfg.bridge).unwrap();
        Some(OpenTrackUdpSink::new(OpenTrackConfig {
            target,
            send_opentrack: cfg.opentrack.is_some(),
            bridge_target: cfg.bridge,
            head_weight: cfg.head_weight,
            gaze_weight: cfg.gaze_weight,
            gaze_yaw_deg: cfg.gaze_yaw_deg,
            gaze_pitch_deg: cfg.gaze_pitch_deg,
            deadzone: cfg.deadzone,
            min_cutoff: cfg.min_cutoff,
            beta: cfg.beta,
            auto_center: cfg.auto_center,
            invert_yaw: cfg.invert_yaw,
            invert_pitch: cfg.invert_pitch,
            invert_roll: cfg.invert_roll,
        })?)
    } else {
        None
    };

    let ctl_server = match cfg.ctl_addr {
        Some(addr) => match CtlServer::bind(addr) {
            Ok(s) => {
                tracing::info!("Control UDP listening on {addr}");
                Some(s)
            }
            Err(e) => {
                tracing::warn!("Could not bind control UDP {addr}: {e}");
                None
            }
        },
        None => None,
    };

    let mut awake = KeepAwakeController::new(cfg.keep_awake, cfg.away_timeout_secs);
    let mut paused = false;
    let mut usb_suspended = false;

    let print_json =
        cfg.json || (cfg.opentrack.is_none() && cfg.bridge.is_none() && cfg.unix_socket.is_none() && !cfg.keep_awake);
    let mut json_sink = print_json.then(JsonStdoutSink::new);

    #[cfg(unix)]
    let mut unix_sink = match &cfg.unix_socket {
        Some(path) => Some(tobii5_linux::outputs::UnixSocketSink::bind(path)?),
        None => None,
    };
    #[cfg(not(unix))]
    if cfg.unix_socket.is_some() {
        tracing::warn!("--unix-socket is only supported on Unix targets; ignoring");
    }

    while running.load(Ordering::SeqCst) {
        if usb_suspended {
            awake.release();
            if let Some(ctl) = &ctl_server {
                while let Some((cmd, from)) = ctl.poll() {
                    match cmd {
                        CtlCommand::ResumeUsb => {
                            usb_suspended = false;
                            ctl.reply(from, &serde_json::json!({"ok": true, "usb_suspended": false}));
                        }
                        CtlCommand::Status => {
                            ctl.reply(from, &status_json(false, paused, true, &awake));
                        }
                        CtlCommand::KeepAwake(on) => {
                            awake.enabled = on;
                            ctl.reply(from, &serde_json::json!({"ok": true, "keep_awake": on}));
                        }
                        _ => {
                            ctl.reply(from, &serde_json::json!({"ok": false, "error": "usb suspended"}));
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }

        let mut client = match TobiiClient::connect(cfg.pid, cfg.serial.as_deref()) {
            Ok(c) => c,
            Err(e) if cfg.reconnect && running.load(Ordering::SeqCst) => {
                tracing::warn!("Connect failed ({e}); retrying in 2s...");
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            Err(e) => return Err(e.into()),
        };

        if let Some(profile_name) = &cfg.profile {
            let blob = tobii5_linux::calibration::load_profile_blob(profile_name)
                .with_context(|| format!("failed to load calibration profile '{profile_name}'"))?;
            client
                .calibration_apply(&blob)
                .with_context(|| format!("failed to apply calibration profile '{profile_name}'"))?;
            tracing::info!("Applied calibration profile '{profile_name}' ({} bytes)", blob.len());
        }
        if let Some(hz) = cfg.freq {
            match client.set_output_frequency(hz) {
                Ok(()) => tracing::info!("Set global output frequency to {hz:.1} Hz"),
                Err(e) => tracing::warn!("set_output_frequency({hz:.1} Hz) ignored: {e}"),
            }
        }
        for &sid in &active_streams {
            match client.subscribe_stream(sid, &[]) {
                Ok(()) => tracing::info!("Subscribed to stream 0x{:04x} ({})", sid, sid),
                Err(e) => tracing::warn!("Could not subscribe to stream 0x{:04x}: {}", sid, e),
            }
        }

        let mut broken_pipe = false;
        let mut disconnect_err: Option<DriverError> = None;
        while running.load(Ordering::SeqCst) {
            if let Some(ctl) = &ctl_server {
                while let Some((cmd, from)) = ctl.poll() {
                    match cmd {
                        CtlCommand::Recenter => {
                            if let Some(sink) = &mut ot_sink {
                                sink.recenter();
                            }
                            ctl.reply(from, &serde_json::json!({"ok": true, "recentered": true}));
                        }
                        CtlCommand::Pause | CtlCommand::Resume | CtlCommand::TogglePause => {
                            let target_pause = match cmd {
                                CtlCommand::Pause => true,
                                CtlCommand::Resume => false,
                                _ => !paused,
                            };
                            if target_pause != paused {
                                paused = target_pause;
                                if paused {
                                    awake.release();
                                    if cfg.pause_leds {
                                        let _ = client.pause_device();
                                        let _ = client.power_save_activate();
                                    }
                                } else if cfg.pause_leds {
                                    let _ = client.power_save_deactivate();
                                    let _ = client.resume_device();
                                }
                            }
                            ctl.reply(from, &serde_json::json!({"ok": true, "paused": paused}));
                        }
                        CtlCommand::KeepAwake(on) => {
                            awake.enabled = on;
                            if !on {
                                awake.release();
                            }
                            ctl.reply(from, &serde_json::json!({"ok": true, "keep_awake": on}));
                        }
                        CtlCommand::SuspendUsb => {
                            usb_suspended = true;
                            awake.release();
                            ctl.reply(from, &serde_json::json!({"ok": true, "usb_suspended": true}));
                            break;
                        }
                        CtlCommand::ResumeUsb => {
                            ctl.reply(from, &serde_json::json!({"ok": true, "usb_suspended": false}));
                        }
                        CtlCommand::Status => {
                            ctl.reply(from, &status_json(true, paused, false, &awake));
                        }
                    }
                }
            }
            if usb_suspended {
                break;
            }

            let pkt = match client.next_async_packet(Duration::from_millis(200)) {
                Ok(Some(p)) => p,
                Ok(None) => {
                    awake.update(None, paused);
                    continue;
                }
                Err(e) => {
                    disconnect_err = Some(e);
                    break;
                }
            };
            if pkt.header.msg_type() != Some(MessageType::Stream) {
                continue;
            }
            let ev = decode_stream_packet(&pkt, cfg.raw);
            match &ev {
                TrackerEvent::Presence { present, .. } => {
                    awake.update(Some(*present), paused);
                }
                TrackerEvent::Gaze(g) if g.gaze_valid => {
                    awake.update(Some(true), paused);
                }
                _ => {
                    awake.update(None, paused);
                }
            }

            if !paused {
                if let Some(sink) = &mut ot_sink {
                    sink.handle_event(&ev)?;
                }
            }
            if let Some(sink) = &mut json_sink {
                match sink.handle_event(&ev) {
                    Ok(()) => {}
                    Err(DriverError::Io(ref e)) if e.kind() == std::io::ErrorKind::BrokenPipe => {
                        broken_pipe = true;
                        break;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            #[cfg(unix)]
            if let Some(sink) = &mut unix_sink {
                sink.handle_event(&ev)?;
            }
        }

        for &sid in &active_streams {
            let _ = client.unsubscribe_stream(sid);
        }
        let _ = client.close();
        awake.release();

        if broken_pipe || !running.load(Ordering::SeqCst) {
            break;
        }
        if usb_suspended {
            continue;
        }
        if let Some(e) = disconnect_err {
            if cfg.reconnect {
                tracing::warn!("Stream disconnected ({e}); retrying in 2s...");
                std::thread::sleep(Duration::from_secs(2));
            } else {
                return Err(e.into());
            }
        }
    }

    Ok(())
}
