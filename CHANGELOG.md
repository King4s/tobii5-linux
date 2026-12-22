# Changelog

All notable changes to `tobii5-linux` are documented in this file.

## v0.3.1 — 2026-12-22

### Changed
- **Upgraded to `fang 2026.12.22+1244` (`107/107` VCs proved, `10/10` Fang tests):**
  - Added 7 formally verified `&[u8]` byte-slice protocol & input validator kernels to `fang/tobii5_core.fg`: `tb5b_header_valid`, `ttp_payload_len_valid`, `ttp_msg_type_valid`, `ttp_header_valid`, `ttp_prefix_is_zero`, `is_profile_name_byte`, and `profile_name_bytes_valid`.
  - Wired verified byte-slice validators into `src/bridge_proto.rs`, `crates/linuxtrack-tobii5/src/lib.rs`, `crates/tgi-tobii5/src/state.rs`, `src/ttp.rs`, and `src/calibration.rs` (including `tb5b_field_offset` in `BridgeFrame::from_bytes`).
  - Upgraded all 7 existing Fang `#[test]` functions from weak range checks to exact runtime `assert_eq!` / `assert!` assertions and added 3 new test suites covering the byte-slice validators.
  - Regenerated `crates/tobii5-verified/src/tobii5_core.rs` and tightened `crates/tobii5-verified/src/lib.rs` to `#[allow(clippy::all)]` (clean under `rustc -D warnings` for both `--crate-type=lib` and `--test`).
  - Relaxed `guide_display_width_mm`'s precondition to `(right_norm - left_norm) > 0.0` (matching its div-by-zero guard; `0.01..=1.0` span validation stays in `guide_span_valid`).
  - Refreshed the portable SHA-256 proof certificate (`fang/tobii5_core.cert.json`).

## v0.3.0 — 2026-12-22

### Added
- **Fang Formal Verification (`54/54` VCs proved, `7/7` Fang tests):** added `apply_axis_sign`, `presence_keep_awake`, `tgi_smooth_step`, and `tgi_extended_axis` to `fang/tobii5_core.fg` and regenerated `crates/tobii5-verified`.
- **Power & IR-LED control (`src/power.rs`, `tobii5d power`):** `pause`, `resume` (opcode `3100`), `sleep`, `wake` (opcodes `3000`/`3010`), and `lowblink get|on|off` (opcodes `1920`/`1930`).
- **Presence Screen Keep-Awake (Linux & Windows):**
  - `tobii5d stream --keep-awake --away-timeout <secs> --presence-only` (Win32 `SetThreadExecutionState` on Windows, D-Bus `ScreenSaver.SimulateUserActivity` / `xdg-screensaver reset` on Linux).
  - `tools/tobii5-win-awake.py` — standalone Windows utility working alongside the official Tobii Windows service via `tobii_stream_engine.dll` with pause/resume (`p` + Enter or UDP `127.0.0.1:4245`) and optional `--pause-leds`.
- **Config file & runtime control (`src/config.rs`):** zero-dependency `config.toml` (`tobii5d config init|path|show`), axis inversion (`--invert-yaw/pitch/roll`), and localhost UDP `tobii5d ctl` (`recenter`, `pause`, `resume`, `toggle-pause`, `keep-awake-on/off`, `suspend-usb`, `resume-usb`, `status`).
- **Full ETS2/ATS in-game Tobii slider support (`crates/tgi-tobii5`):** `update_advanced_settings` and `update_simple_settings` now drive Extended View sensitivity, gaze/head ratio, deadzone, clamping, and smoothing using Fang-verified kernels.
- **Enhanced GUI calibration wizard (`tools/tobii5-calibrate.py`):** multi-monitor `--geometry`, Linux EDID physical size auto-detection (`/sys/class/drm/*/edid`), and automatic `tobii5d ctl suspend-usb`/`resume-usb`.
- **1-command Linux installer (`linux/install.sh`):** downloads and verifies `SHA256SUMS.txt`, installs udev rules, `tobii5d`, `tobii5-calibrate.py`, `liblinuxtrack.so.0`, optional `--systemd`, and `--proton` auto-detection for Steam & Flatpak ETS2/ATS.
- **Broader Linux compatibility & CI:** Linux release artifacts built on `ubuntu-22.04` (glibc 2.35 for SteamOS, Debian 12, and Ubuntu 22.04+); Windows release now includes `tobii5d.exe` and `tobii5-win-awake.py`; CI now runs `py_compile`, `bash -n`, and `ctypes` `dlopen`/`CDLL` smoke tests.

## v0.2.1 — 2026-12-22

- Expanded Fang verification to `48/48` VCs proved and extracted the shared zero-dependency `crates/tobii5-verified` crate used by `tobii5d`, `liblinuxtrack.so.0`, and `tobii_gameintegration_x64.dll`.

## v0.2.0 — 2026-12-21

- Added IS5 Display Setup (`1440`/`1480`), Eye Calibration (`1010`–`1120`), profile storage (`tobii5d profile`), `--json-rpc`, and fullscreen `tools/tobii5-calibrate.py` GUI wizard.

## v0.1.0 — 2026-12-21

- Initial public release with `tobii5d`, `liblinuxtrack.so.0`, `tobii_gameintegration_x64.dll`, `99-tobii-eyetracker5.rules`, `tobii5d.service`, `33/33` Fang VCs, and `docs/ETS2_ATS.md`.
