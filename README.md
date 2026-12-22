# tobii5-linux (`tobii5d`)

Open-source pure-Rust user-space USB driver for the **Tobii Eye Tracker 5** (`VID 0x2104`, `PID 0x0313`, `IS5LEYETRACKER5`) and compatible Tobii IS5/EyeChip devices on Linux — reverse-engineered from the Windows driver binaries and live-verified against hardware.

This project is organized into **two parts**:

1. **Part 1 — General Tobii Eye Tracker 5 Support on Linux (`tobii5d`)**
   - Pure-Rust user-space USB driver using [`nusb`](https://crates.io/crates/nusb) (no `libusb` C dependency; talks directly to Linux `usbdevfs`).
   - udev rules, optional `systemd` user service, and complete protocol documentation ([docs/PROTOCOL.md](docs/PROTOCOL.md)).
   - Formally verified core math, state, and byte-slice protocol/input validator kernels in [fang/tobii5_core.fg](fang/tobii5_core.fg) (`107/107` VCs proved, `10/10` runtime Fang tests, SHA-256 certificate in [fang/tobii5_core.cert.json](fang/tobii5_core.cert.json)), shared across `tobii5d` and both shims via `crates/tobii5-verified`.
   - General-purpose outputs for **any Linux app or game**: NDJSON stdout (`--json`), UNIX domain socket (`--unix-socket`), OpenTrack UDP (`127.0.0.1:4242`), and the open **96-byte little-endian `TB5B` UDP bridge** (`127.0.0.1:4243`).

2. **Part 2 — Euro Truck Simulator 2 (ETS2) & American Truck Simulator (ATS) Support**
   - **Native Linux ETS2 / ATS (no OpenTrack):** drop-in **`liblinuxtrack.so.0`** C-ABI shim (`crates/linuxtrack-tobii5`).
   - **Steam Proton ETS2 / ATS (built-in Tobii Eye Tracking menu):** drop-in **`tobii_gameintegration_x64.dll`** shim (`crates/tgi-tobii5`) implementing the MSVC x64 C++ vtables and flat C exports.
   - **OpenTrack UDP fallback:** works out of the box alongside or instead of `--bridge`.
   - Full step-by-step setup and troubleshooting: **[docs/ETS2_ATS.md](docs/ETS2_ATS.md)**.
   - *(These shims can also work with other native LinuxTrack-compatible games or Proton titles using a compatible Tobii Game Integration DLL.)*

---

## Download Prebuilt Binaries

Prebuilt release artifacts are published on GitHub Releases:

- **[Latest Release (`tobii5-linux`)](https://github.com/King4s/tobii5-linux/releases/latest)**

Each release includes:
- `tobii5d` — Linux x86_64 daemon built on Ubuntu 22.04 / glibc 2.35 for SteamOS, Debian 12, and Ubuntu 22.04+ (**Part 1**)
- `tobii5d.exe` — Windows x86_64 daemon & CLI (**Part 1**)
- `tobii5-calibrate.py` — fullscreen Linux GUI display setup & eye calibration wizard with EDID & multi-monitor support (**Part 1**)
- `tobii5-win-awake.py` — Windows Presence Screen Keep-Awake & pause utility running alongside the official Tobii Windows service (**Part 1**)
- `install.sh` — 1-command Linux installer with `SHA256SUMS.txt` verification (**Part 1 + 2**)
- `99-tobii-eyetracker5.rules` — udev rules for non-root USB access (**Part 1**)
- `tobii5d.service` — `systemd` user service unit (**Part 1**)
- `liblinuxtrack.so.0` — Native Linux ETS2/ATS & LinuxTrack shim (**Part 2**)
- `tobii_gameintegration_x64.dll` — Steam Proton / Windows ETS2/ATS Tobii Game Integration shim (**Part 2**)
- `SHA256SUMS.txt` — checksums for verifying downloaded files (`sha256sum -c SHA256SUMS.txt`)

### One-Command Linux Install

```bash
curl -fsSL https://github.com/King4s/tobii5-linux/releases/latest/download/install.sh | bash -s -- --systemd --proton
```
*(Omit `--proton` for native Linux only, or pass `--from-dir <dir>` to install locally downloaded assets.)*

---

## Part 1: General Tobii Eye Tracker 5 Setup on Linux

### 1. Install udev Rules & Daemon

```bash
# Allow your user to access /dev/bus/usb/* for Tobii EyeChip devices (VID 0x2104)
sudo install -Dm644 linux/99-tobii-eyetracker5.rules /etc/udev/rules.d/99-tobii-eyetracker5.rules
sudo udevadm control --reload-rules && sudo udevadm trigger

# Install the daemon binary (from a release download or target/release/tobii5d)
install -Dm755 tobii5d ~/.local/bin/tobii5d

# Verify hardware detection (read-only) and inspect device info
tobii5d probe
tobii5d info
```

### 2. Stream Tracking Data

`tobii5d stream` supports multiple simultaneous outputs for general Linux applications:

```bash
# TB5B UDP bridge (127.0.0.1:4243) + OpenTrack UDP (127.0.0.1:4242)
tobii5d stream \
  --bridge 127.0.0.1:4243 \
  --opentrack 127.0.0.1:4242 \
  --head-weight 0.75 --gaze-weight 0.25 \
  --deadzone 0.06 --min-cutoff 1.2 --beta 0.02 \
  --auto-center --reconnect

# NDJSON stdout for custom scripts/tools
tobii5d stream --json

# UNIX domain socket for local IPC consumers
tobii5d stream --unix-socket "$XDG_RUNTIME_DIR/tobii5d.sock"
```

### 3. Display Setup & Eye Calibration (No Windows Required)

`tobii5d` implements the full IS5 display-geometry and eye-calibration protocol reverse-engineered from `platform_runtime_IS5LEYETRACKER5_service.exe` and `Tobii.Configuration.exe` (moving-lines marker spacing: `252.0 mm`, default tilt: `20°`).

**Fullscreen GUI wizard** (uses Python 3 stdlib + `tkinter`, zero pip dependencies):

```bash
# 4-step wizard: Eye Positioning → Moving Lines Display Setup → Calibration → Live Verification
python3 tools/tobii5-calibrate.py

# Jump directly to a single step
python3 tools/tobii5-calibrate.py --mode display
python3 tools/tobii5-calibrate.py --mode calibrate --points 7 --profile default
python3 tools/tobii5-calibrate.py --mode verify
```

**Headless CLI equivalents:**

```bash
# Back up your existing Windows calibration first (optional)
tobii5d profile save windows-backup

# Read or set physical display geometry (mm)
tobii5d display get
tobii5d display set --width-mm 597 --height-mm 336 --offset-x-mm 0 --bottom-mm 15 --tilt-deg 20

# Run CLI calibration and save profile to ~/.config/tobii5/profiles/default.bin
tobii5d calibrate --points 7 --save default

# Manage and apply saved profiles
tobii5d profile list
tobii5d profile apply default
tobii5d stream --profile default --bridge 127.0.0.1:4243 --auto-center --reconnect
```

### 4. Runtime Control, Power/IR-LEDs, `config.toml` & Presence Keep-Awake

```bash
# Generate and inspect persistent config (~/.config/tobii5/config.toml or %APPDATA%\tobii5\config.toml)
tobii5d config init
tobii5d config show

# Control a running `tobii5d stream` instance (default UDP 127.0.0.1:4244)
tobii5d ctl recenter
tobii5d ctl toggle-pause     # pauses output (and IR LEDs when --pause-leds / pause_leds_on_pause=true)
tobii5d ctl keep-awake-on    # or keep-awake-off
tobii5d ctl status

# Direct hardware power & IR-LED control
tobii5d power pause          # turn off IR emitters (opcode 3100 = 1)
tobii5d power resume         # turn emitters back on (opcode 3100 = 0)
tobii5d power sleep          # power-save mode (opcode 3000)
tobii5d power wake           # wake from power-save (opcode 3010)
tobii5d power lowblink get   # or on | off (opcodes 1920 / 1930)
```

**Windows Presence Screen Keep-Awake (with official Tobii service running):**

```powershell
# Keeps the Windows display awake while seated in front of the tracker;
# releases sleep lock after 10 s away or when paused ('p' + Enter, or UDP 127.0.0.1:4245).
python tools/tobii5-win-awake.py --away-timeout 10 --pause-leds --verbose
```

**Linux / standalone Presence Screen Keep-Awake (`tobii5d`):**

```bash
tobii5d stream --keep-awake --presence-only --away-timeout 10 --pause-leds
```

### 5. Optional `systemd` User Service

The provided unit ([linux/tobii5d.service](linux/tobii5d.service)) starts `tobii5d` with `--bridge 127.0.0.1:4243`, `--opentrack 127.0.0.1:4242`, `--unix-socket %t/tobii5d.sock`, `--auto-center`, and `--reconnect`:

```bash
install -Dm644 linux/tobii5d.service ~/.config/systemd/user/tobii5d.service
systemctl --user daemon-reload
systemctl --user enable --now tobii5d.service
```

### 6. Verify the Formal Proof Certificate

```bash
fang cert --verify fang/tobii5_core.cert.json
```

---

## Part 2: ETS2 / ATS Quick Start

See **[docs/ETS2_ATS.md](docs/ETS2_ATS.md)** for full instructions, Flatpak Steam paths, custom ports, and troubleshooting.

Start `tobii5d` first:

```bash
tobii5d stream \
  --bridge 127.0.0.1:4243 \
  --head-weight 0.75 --gaze-weight 0.25 \
  --deadzone 0.06 --min-cutoff 1.2 --beta 0.02 \
  --auto-center --reconnect
```

### Option A: Native Linux ETS2 / ATS (`liblinuxtrack.so.0`, No OpenTrack)

```bash
sudo install -Dm755 liblinuxtrack.so.0 /usr/local/lib/liblinuxtrack.so.0
sudo ln -sf /usr/local/lib/liblinuxtrack.so.0 /usr/local/lib/liblinuxtrack.so
sudo ldconfig
```

Enable TrackIR in `config.cfg`:
- **ETS2:** `~/.local/share/Euro Truck Simulator 2/config.cfg` → `uset g_trackir "1"`
- **ATS:** `~/.local/share/American Truck Simulator/config.cfg` → `uset g_trackir "1"`

### Option B: Steam Proton ETS2 / ATS (`tobii_gameintegration_x64.dll`, Built-In Tobii Menu)

Back up the stock DLL and replace it with our shim:

```bash
# Euro Truck Simulator 2
ETS2_BIN="$HOME/.steam/steam/steamapps/common/Euro Truck Simulator 2/bin/win_x64"
cp "$ETS2_BIN/tobii_gameintegration_x64.dll" "$ETS2_BIN/tobii_gameintegration_x64.dll.orig"
cp tobii_gameintegration_x64.dll "$ETS2_BIN/tobii_gameintegration_x64.dll"

# American Truck Simulator
ATS_BIN="$HOME/.steam/steam/steamapps/common/American Truck Simulator/bin/win_x64"
cp "$ATS_BIN/tobii_gameintegration_x64.dll" "$ATS_BIN/tobii_gameintegration_x64.dll.orig"
cp tobii_gameintegration_x64.dll "$ATS_BIN/tobii_gameintegration_x64.dll"
```

Launch ETS2 or ATS under **Proton** — the built-in **Tobii Eye Tracking** menu connects directly to `tobii5d` on `127.0.0.1:4243` (override with `TOBII5_BRIDGE_ADDR=127.0.0.1:<port>` if needed).

### Option C: OpenTrack UDP Fallback

```bash
tobii5d stream --opentrack 127.0.0.1:4242 --auto-center --reconnect
```

Select **UDP over network (port 4242)** as Input in OpenTrack.

---

## Architecture & Workspace Layout

- **USB interface:** targets Interface `0` (`MI_00`, Tobii `EyeChip` proprietary SCP/TTP endpoint; `EP_OUT=0x05`, `EP_IN=0x83`). Interfaces `1`/`2` (`Tobii Hello Sensor`) are standard UVC/V4L2 IR camera endpoints.
- **Bridge protocol:** shared 96-byte little-endian `TB5B` localhost UDP frame (`src/bridge_proto.rs`, default `127.0.0.1:4243`).

| Path | Description |
| --- | --- |
| `src/` | **Part 1:** `tobii5d` daemon (`probe`, `info`, `display`, `calibrate`, `profile`, `stream`), USB/SCP/TTP/auth, stream parser, outputs, and `TB5B` bridge protocol |
| `src/calibration.rs`, `src/cli_calibrate.rs` | **Part 1:** Display setup (`1440`/`1480`), eye calibration (`1010`–`1120`), profile storage (`~/.config/tobii5/profiles/`), and `--json-rpc` bridge |
| `tools/tobii5-calibrate.py` | **Part 1:** Fullscreen Linux GUI wizard (eye positioning, moving lines display setup, calibration, gaze verification; stdlib + `tkinter`) |
| `crates/tobii5-verified/` | Shared zero-dependency Fang-verified (`fang/tobii5_core.fg`, `107/107` VCs proved) kernels for chunking, TTP header/prefix/length validation, `TB5B` header/offset validation, profile-name ASCII allowlist validation, fixed-point conversion, deadzone, blending, One-Euro filter, centering, ring indexing, display/guide geometry, gaze normalization, axis sign, Presence keep-awake, and TGI Extended View blending/smoothing |
| `src/power.rs`, `src/config.rs` | **Part 1:** Hardware power/pause/low-blink opcodes, `KeepAwakeController`, zero-dep `config.toml`, and `tobii5d ctl` UDP server/client |
| `tools/tobii5-win-awake.py` | **Part 1:** Standalone Windows Presence Screen Keep-Awake & pause utility via `tobii_stream_engine.dll` |
| `linux/install.sh` | **Part 1 + 2:** 1-command Linux installer with `SHA256SUMS.txt` verification and Steam/Flatpak Proton ETS2/ATS auto-detection |
| `src/verified.rs` | Re-export shim pointing to `tobii5_verified::*` |
| `crates/linuxtrack-tobii5/` | **Part 2:** drop-in `liblinuxtrack.so.0` C-ABI shim for native Linux ETS2/ATS & LinuxTrack games (uses `tobii5-verified`) |
| `crates/tgi-tobii5/` | **Part 2:** drop-in `tobii_gameintegration_x64.dll` shim with MSVC x64 C++ vtables for Proton/Windows ETS2/ATS (uses `tobii5-verified`) |
| `linux/` | udev rules (`99-tobii-eyetracker5.rules`) and `systemd` user service (`tobii5d.service`) |
| `docs/PROTOCOL.md` | Full SCP control, USB bulk framing, TTP/TLV, HMAC-MD5 PPU unlock, and live-verified `0x0500` stream schema |
| `docs/ETS2_ATS.md` | Detailed ETS2 & ATS installation and troubleshooting guide |

## Building from Source

```bash
# Run tests and lint across the workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Linux: build tobii5d and liblinuxtrack.so.0
cargo build --release -p tobii5-linux
RUSTFLAGS="-C link-arg=-Wl,-soname,liblinuxtrack.so.0" cargo build --release -p linuxtrack-tobii5
readelf -d target/release/liblinuxtrack_tobii5.so | grep SONAME

# Windows (or cross-target MSVC): build tobii_gameintegration_x64.dll
cargo build --release -p tobii_gameintegration_x64
```

## Hardware Verification Notes

- Verified live against `IS5_Large_Eyetracker_5` (`2104:0313`, FW `02a1a6a977`): `259/263` valid gaze/eye frames at `33.1 Hz` (pupil diameters ~4.5 mm, 3D UCS eye origins in mm).
- Both shims pass automated unit tests and end-to-end `ctypes` `dlopen`/`LoadLibrary` tests over the `TB5B` UDP bridge.

## License

Dual-licensed under either of:

- **MIT License** ([LICENSE-MIT](LICENSE-MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))

at your option.

## Disclaimer

`tobii5-linux` is an independent open-source community project. It is **not** affiliated with, sponsored by, or endorsed by **Tobii AB** or **SCS Software**. All product names, trademarks, and registered trademarks are the property of their respective owners.
