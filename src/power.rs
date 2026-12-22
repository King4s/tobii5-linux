//! Power, IR-LED pause, low-blink mode, and Presence screen keep-awake control.
//!
//! Opcodes verified from `platform_runtime_IS5LEYETRACKER5_service.exe`:
//! - `1920` (`0x0780`): `get_lowblinkmode` (`FUN_1402c6790`)
//! - `1930` (`0x078A`): `set_lowblinkmode` (`FUN_1402c67b0`)
//! - `3000` (`0x0BB8`): `power_save_activate` (`FUN_1402c6c40`)
//! - `3010` (`0x0BC2`): `power_save_deactivate` (`FUN_1402c6c60`)
//! - `3100` (`0x0C1C`): `pause_device` / `resume_device` (`FUN_1402c6d80`, `u32` `1`=pause, `0`=resume)

use crate::commands::TobiiClient;
use crate::ttp::{TlvEncoder, TlvItem};
use crate::verified;
use crate::{DriverError, Result};
use std::time::{Duration, Instant};

pub const OP_GET_LOWBLINKMODE: u32 = 1920; // 0x0780
pub const OP_SET_LOWBLINKMODE: u32 = 1930; // 0x078A
pub const OP_POWER_SAVE_ACTIVATE: u32 = 3000; // 0x0BB8
pub const OP_POWER_SAVE_DEACTIVATE: u32 = 3010; // 0x0BC2
pub const OP_PAUSE_DEVICE: u32 = 3100; // 0x0C1C

#[cfg(windows)]
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
#[cfg(windows)]
const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
#[cfg(windows)]
const ES_CONTINUOUS: u32 = 0x8000_0000;

#[cfg(windows)]
extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

/// Encode a boolean flag as a single TLV `u32` (`0` or `1`).
pub fn encode_u32_flag(enabled: bool) -> Vec<u8> {
    let mut enc = TlvEncoder::new();
    enc.push_u32(u32::from(enabled));
    enc.into_bytes()
}

/// Decode a single TLV `u32` flag (`!= 0` => `true`).
pub fn parse_u32_flag(tlvs: &[TlvItem]) -> Result<bool> {
    tlvs.iter()
        .find_map(TlvItem::as_u32)
        .map(|v| v != 0)
        .ok_or_else(|| DriverError::Protocol("response missing u32 flag".into()))
}

impl TobiiClient {
    /// Opcode `3100` (`pause_device`, `FUN_1402c6d80` with `1`): pause tracking and IR emitters.
    pub fn pause_device(&mut self) -> Result<()> {
        let body = encode_u32_flag(true);
        let _ = self.request(OP_PAUSE_DEVICE, &body, Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `3100` (`resume_device`, `FUN_1402c6d80` with `0`): resume tracking and IR emitters.
    pub fn resume_device(&mut self) -> Result<()> {
        let body = encode_u32_flag(false);
        let _ = self.request(OP_PAUSE_DEVICE, &body, Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `3000` (`power_save_activate`, `FUN_1402c6c40`).
    pub fn power_save_activate(&mut self) -> Result<()> {
        let _ = self.request(OP_POWER_SAVE_ACTIVATE, &[], Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `3010` (`power_save_deactivate`, `FUN_1402c6c60`).
    pub fn power_save_deactivate(&mut self) -> Result<()> {
        let _ = self.request(OP_POWER_SAVE_DEACTIVATE, &[], Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1920` (`get_lowblinkmode`, `FUN_1402c6790`).
    pub fn get_lowblink_mode(&mut self) -> Result<bool> {
        let resp = self.request(OP_GET_LOWBLINKMODE, &[], Duration::from_secs(3))?;
        parse_u32_flag(&resp.decode_tlvs()?)
    }

    /// Opcode `1930` (`set_lowblinkmode`, `FUN_1402c67b0`).
    pub fn set_lowblink_mode(&mut self, enabled: bool) -> Result<()> {
        let body = encode_u32_flag(enabled);
        let _ = self.request(OP_SET_LOWBLINKMODE, &body, Duration::from_secs(3))?;
        Ok(())
    }
}

/// Cross-platform screen keep-awake controller driven by Fang-verified
/// `presence_keep_awake(present, away_secs, away_timeout_secs, paused)`.
#[derive(Debug)]
pub struct KeepAwakeController {
    pub enabled: bool,
    pub away_timeout_secs: u64,
    present: bool,
    last_present_at: Option<Instant>,
    holding: bool,
    #[cfg(unix)]
    last_unix_poke: Option<Instant>,
}

impl KeepAwakeController {
    pub fn new(enabled: bool, away_timeout_secs: u64) -> Self {
        Self {
            enabled,
            away_timeout_secs,
            present: false,
            last_present_at: None,
            holding: false,
            #[cfg(unix)]
            last_unix_poke: None,
        }
    }

    pub fn is_present(&self) -> bool {
        self.present
    }

    pub fn is_holding(&self) -> bool {
        self.holding
    }

    pub fn away_secs(&self) -> u64 {
        if self.present {
            0
        } else {
            self.last_present_at
                .map(|t| t.elapsed().as_secs())
                .unwrap_or(u64::MAX)
        }
    }

    /// Compute whether the display should be held awake without applying OS side effects.
    pub fn compute_should_hold(&self, paused: bool) -> bool {
        if !self.enabled {
            return false;
        }
        verified::presence_keep_awake(self.present, self.away_secs(), self.away_timeout_secs, paused)
    }

    /// Update presence state and apply/release the OS keep-awake assertion.
    pub fn update(&mut self, present: Option<bool>, paused: bool) -> bool {
        if let Some(p) = present {
            self.present = p;
            if p {
                self.last_present_at = Some(Instant::now());
            }
        }
        let should_hold = self.compute_should_hold(paused);
        self.apply_os_state(should_hold);
        self.holding = should_hold;
        should_hold
    }

    /// Immediately release any held OS keep-awake assertion (used on pause/shutdown).
    pub fn release(&mut self) {
        if self.holding {
            self.apply_os_state(false);
            self.holding = false;
        }
    }

    #[cfg(windows)]
    fn apply_os_state(&mut self, hold: bool) {
        if hold == self.holding {
            return;
        }
        let flags = if hold {
            ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        unsafe {
            let _ = SetThreadExecutionState(flags);
        }
    }

    #[cfg(unix)]
    fn apply_os_state(&mut self, hold: bool) {
        if !hold {
            self.last_unix_poke = None;
            return;
        }
        let due = self
            .last_unix_poke
            .map(|t| t.elapsed() >= Duration::from_secs(20))
            .unwrap_or(true);
        if !due {
            return;
        }
        self.last_unix_poke = Some(Instant::now());
        let poked = std::process::Command::new("dbus-send")
            .args([
                "--session",
                "--dest=org.freedesktop.ScreenSaver",
                "--type=method_call",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver.SimulateUserActivity",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !poked {
            let _ = std::process::Command::new("xdg-screensaver")
                .arg("reset")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }

    #[cfg(not(any(windows, unix)))]
    fn apply_os_state(&mut self, _hold: bool) {}
}

impl Drop for KeepAwakeController {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ttp::decode_tlvs;

    #[test]
    fn encodes_and_parses_u32_flag() {
        let on = encode_u32_flag(true);
        let off = encode_u32_flag(false);
        assert!(parse_u32_flag(&decode_tlvs(&on).unwrap()).unwrap());
        assert!(!parse_u32_flag(&decode_tlvs(&off).unwrap()).unwrap());
        assert!(parse_u32_flag(&[]).is_err());
    }

    #[test]
    fn keep_awake_respects_presence_grace_and_pause() {
        let mut ctrl = KeepAwakeController::new(true, 10);
        assert!(!ctrl.compute_should_hold(false));
        ctrl.present = true;
        assert!(ctrl.compute_should_hold(false));
        assert!(!ctrl.compute_should_hold(true));
        ctrl.present = false;
        ctrl.last_present_at = Some(Instant::now() - Duration::from_secs(3));
        assert!(ctrl.compute_should_hold(false));
        ctrl.last_present_at = Some(Instant::now() - Duration::from_secs(12));
        assert!(!ctrl.compute_should_hold(false));
        ctrl.enabled = false;
        ctrl.present = true;
        assert!(!ctrl.compute_should_hold(false));
    }
}
