//! `tobii5d` CLI and user-space driver daemon for Tobii Eye Tracker 5 on Linux.

mod cli_calibrate;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use cli_calibrate::{cmd_calibrate, cmd_display, cmd_profile, CalibrateArgs, DisplayAction, ProfileAction};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tobii5_linux::commands::TobiiClient;
use tobii5_linux::outputs::{JsonStdoutSink, OpenTrackConfig, OpenTrackUdpSink};
use tobii5_linux::streams::{decode_stream_packet, STREAM_GAZE, STREAM_NOTIFY, STREAM_USER_PRESENCE};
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
    /// Stream gaze/head-pose telemetry to stdout, Unix socket, and/or OpenTrack UDP.
    Stream {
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

        /// Weight assigned to head yaw/pitch when blending with gaze.
        #[arg(long, default_value_t = 0.75)]
        head_weight: f64,

        /// Weight assigned to gaze yaw/pitch when blending with head pose.
        #[arg(long, default_value_t = 0.25)]
        gaze_weight: f64,

        /// Horizontal full-span yaw range in degrees for gaze->6DoF mapping.
        #[arg(long, default_value_t = 35.0)]
        gaze_yaw_deg: f64,

        /// Vertical full-span pitch range in degrees for gaze->6DoF mapping.
        #[arg(long, default_value_t = 25.0)]
        gaze_pitch_deg: f64,

        /// Normalized radial gaze deadzone (0.0..0.99).
        #[arg(long, default_value_t = 0.06)]
        deadzone: f64,

        /// One-Euro filter minimum cutoff frequency in Hz (lower = calmer at rest).
        #[arg(long, default_value_t = 1.2)]
        min_cutoff: f64,

        /// One-Euro filter speed coefficient (higher = faster response to turns).
        #[arg(long, default_value_t = 0.02)]
        beta: f64,

        /// Zero OpenTrack output on the first valid pose received.
        #[arg(long)]
        auto_center: bool,

        /// Automatically reconnect every 2s if USB disconnects or fails to open.
        #[arg(long)]
        reconnect: bool,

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
        Command::Stream {
            profile,
            streams,
            freq,
            opentrack,
            bridge,
            head_weight,
            gaze_weight,
            gaze_yaw_deg,
            gaze_pitch_deg,
            deadzone,
            min_cutoff,
            beta,
            auto_center,
            reconnect,
            json,
            unix_socket,
            raw,
        } => cmd_stream(StreamConfig {
            pid: cli.pid,
            serial: cli.serial,
            profile,
            stream_ids: parse_stream_list(&streams),
            freq,
            opentrack,
            bridge,
            head_weight,
            gaze_weight,
            gaze_yaw_deg,
            gaze_pitch_deg,
            deadzone,
            min_cutoff,
            beta,
            auto_center,
            reconnect,
            json,
            unix_socket,
            raw,
        }),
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
    head_weight: f64,
    gaze_weight: f64,
    gaze_yaw_deg: f64,
    gaze_pitch_deg: f64,
    deadzone: f64,
    min_cutoff: f64,
    beta: f64,
    auto_center: bool,
    reconnect: bool,
    json: bool,
    unix_socket: Option<PathBuf>,
    raw: bool,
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
    let active_streams = if cfg.stream_ids.is_empty() {
        vec![STREAM_GAZE, STREAM_NOTIFY, STREAM_USER_PRESENCE]
    } else {
        cfg.stream_ids.clone()
    };

    let mut ot_sink = if cfg.opentrack.is_some() || cfg.bridge.is_some() {
        let target = cfg
            .opentrack
            .or(cfg.bridge)
            .unwrap();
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
        })?)
    } else {
        None
    };

    let print_json =
        cfg.json || (cfg.opentrack.is_none() && cfg.bridge.is_none() && cfg.unix_socket.is_none());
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
            let pkt = match client.next_async_packet(Duration::from_millis(500)) {
                Ok(Some(p)) => p,
                Ok(None) => continue,
                Err(e) => {
                    disconnect_err = Some(e);
                    break;
                }
            };
            if pkt.header.msg_type() != Some(MessageType::Stream) {
                continue;
            }
            let ev = decode_stream_packet(&pkt, cfg.raw);
            if let Some(sink) = &mut ot_sink {
                sink.handle_event(&ev)?;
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

        if broken_pipe || !running.load(Ordering::SeqCst) {
            break;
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
