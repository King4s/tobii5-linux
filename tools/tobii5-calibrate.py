#!/usr/bin/env python3
"""Fullscreen Display Setup & Eye Calibration wizard for tobii5-linux.

Uses only the Python 3 standard library + tkinter (no pip dependencies).
Communicates with the `tobii5d` binary via `stream --json`, `display set`,
and `calibrate --json-rpc`.
"""

import argparse
import json
import math
import os
import queue
import shutil
import subprocess
import sys
import threading
import tkinter as tk
from pathlib import Path

IS5_GUIDE_WIDTH_MM = 252.0
IS5_DEFAULT_BOTTOM_MM = 15.0
IS5_DEFAULT_TILT_DEG = 20.0

POINTS_BY_COUNT = {
    5: [(0.5, 0.5), (0.15, 0.15), (0.85, 0.15), (0.85, 0.85), (0.15, 0.85)],
    6: [(0.15, 0.2), (0.5, 0.2), (0.85, 0.2), (0.85, 0.8), (0.5, 0.8), (0.15, 0.8)],
    7: [
        (0.5, 0.5),
        (0.15, 0.15),
        (0.85, 0.15),
        (0.85, 0.85),
        (0.15, 0.85),
        (0.5, 0.15),
        (0.5, 0.85),
    ],
    9: [
        (0.5, 0.5),
        (0.15, 0.15),
        (0.5, 0.15),
        (0.85, 0.15),
        (0.85, 0.5),
        (0.85, 0.85),
        (0.5, 0.85),
        (0.15, 0.85),
        (0.15, 0.5),
    ],
}

VERIFY_TARGETS = [(0.5, 0.5), (0.2, 0.2), (0.8, 0.2), (0.8, 0.8), (0.2, 0.8)]

BG = "#0e1116"
FG = "#e6edf3"
MUTED = "#8b949e"
ACCENT = "#38bdf8"
OK_COLOR = "#3fb950"
WARN_COLOR = "#d29922"
ERR_COLOR = "#f85149"


def find_tobii5d(explicit: str | None) -> str:
    if explicit:
        return explicit
    on_path = shutil.which("tobii5d")
    if on_path:
        return on_path
    candidates = [
        Path.home() / ".local" / "bin" / "tobii5d",
        Path(__file__).resolve().parent.parent / "target" / "release" / "tobii5d",
        Path(__file__).resolve().parent.parent / "dist" / "linux-x86_64" / "tobii5d",
    ]
    for path in candidates:
        if path.is_file() and os.access(path, os.X_OK):
            return str(path)
    return "tobii5d"


def compute_display_mm(left_norm: float, right_norm: float, aspect_w: float, aspect_h: float):
    span = max(0.05, min(1.0, right_norm - left_norm))
    width_mm = IS5_GUIDE_WIDTH_MM / span
    height_mm = width_mm * (aspect_h / aspect_w)
    offset_x_mm = ((left_norm + right_norm) * 0.5 - 0.5) * width_mm
    return width_mm, height_mm, offset_x_mm


def read_linux_edid_mm() -> tuple[float, float, str] | None:
    """Read physical monitor (width_mm, height_mm, connector) from /sys/class/drm/*/edid."""
    drm = Path("/sys/class/drm")
    if not drm.is_dir():
        return None
    for edid_path in sorted(drm.glob("card*-*/edid")):
        try:
            data = edid_path.read_bytes()
        except OSError:
            continue
        if len(data) < 128 or data[:8] != b"\x00\xff\xff\xff\xff\xff\xff\x00":
            continue
        # Detailed Timing Descriptor #1 (bytes 54..71): image size in mm (12-bit each).
        w_mm = data[66] | ((data[68] & 0xF0) << 4)
        h_mm = data[67] | ((data[68] & 0x0F) << 8)
        if w_mm >= 150 and h_mm >= 100:
            return float(w_mm), float(h_mm), edid_path.parent.name
        # Fallback to Basic Display Parameters (bytes 21, 22 in cm).
        w_cm, h_cm = data[21], data[22]
        if w_cm >= 15 and h_cm >= 10:
            return float(w_cm * 10), float(h_cm * 10), edid_path.parent.name
    return None


def send_ctl_best_effort(binary: str, ctl_addr: str | None, command: str) -> None:
    if not ctl_addr:
        return
    try:
        subprocess.run(
            [binary, "ctl", "--addr", ctl_addr, command],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=3,
            check=False,
        )
    except Exception:
        pass


class StreamReader:
    """Background reader for `tobii5d stream --json`."""

    def __init__(self, binary: str, extra_args: list[str] | None = None):
        self.binary = binary
        self.extra_args = extra_args or []
        self.proc: subprocess.Popen | None = None
        self.queue: queue.Queue[dict] = queue.Queue(maxsize=256)
        self._thread: threading.Thread | None = None
        self.last_error: str | None = None

    def start(self) -> None:
        self.stop()
        cmd = [self.binary, *self.extra_args, "stream", "--json"]
        try:
            self.proc = subprocess.Popen(
                cmd,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                bufsize=1,
            )
        except OSError as exc:
            self.last_error = f"Failed to start {self.binary}: {exc}"
            return
        self._thread = threading.Thread(target=self._read_loop, daemon=True)
        self._thread.start()

    def _read_loop(self) -> None:
        proc = self.proc
        if not proc or not proc.stdout:
            return
        for line in proc.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                ev = json.loads(line)
            except json.JSONDecodeError:
                continue
            try:
                self.queue.put_nowait(ev)
            except queue.Full:
                try:
                    self.queue.get_nowait()
                    self.queue.put_nowait(ev)
                except queue.Empty:
                    pass
        if proc.stderr:
            err = proc.stderr.read().strip()
            if err:
                self.last_error = err.splitlines()[-1]

    def drain_latest(self) -> dict | None:
        latest = None
        while True:
            try:
                ev = self.queue.get_nowait()
            except queue.Empty:
                break
            if ev.get("type") == "gaze":
                latest = ev
        return latest

    def stop(self) -> None:
        if self.proc is not None:
            try:
                self.proc.terminate()
                self.proc.wait(timeout=2)
            except Exception:
                try:
                    self.proc.kill()
                except Exception:
                    pass
            self.proc = None


class CalibrateRpc:
    """Synchronous line-delimited JSON-RPC client for `tobii5d calibrate --json-rpc`."""

    def __init__(self, binary: str, extra_args: list[str] | None = None):
        self.binary = binary
        self.extra_args = extra_args or []
        self.proc: subprocess.Popen | None = None

    def open(self) -> None:
        self.close()
        cmd = [self.binary, *self.extra_args, "calibrate", "--json-rpc"]
        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )

    def call(self, payload: dict) -> dict:
        if not self.proc or not self.proc.stdin or not self.proc.stdout:
            raise RuntimeError("calibration RPC process is not running")
        self.proc.stdin.write(json.dumps(payload) + "\n")
        self.proc.stdin.flush()
        line = self.proc.stdout.readline()
        if not line:
            err = self.proc.stderr.read().strip() if self.proc.stderr else ""
            raise RuntimeError(err or "calibration RPC closed unexpectedly")
        return json.loads(line)

    def close(self) -> None:
        if self.proc is not None:
            try:
                if self.proc.stdin:
                    self.proc.stdin.write(json.dumps({"cmd": "quit"}) + "\n")
                    self.proc.stdin.flush()
                self.proc.wait(timeout=3)
            except Exception:
                try:
                    self.proc.terminate()
                    self.proc.wait(timeout=1)
                except Exception:
                    try:
                        self.proc.kill()
                    except Exception:
                        pass
            self.proc = None


class TobiiWizardApp:
    def __init__(self, args: argparse.Namespace):
        self.args = args
        self.binary = find_tobii5d(args.tobii5d)
        self.extra_args: list[str] = []
        if args.pid:
            self.extra_args.extend(["--pid", args.pid])
        if args.serial:
            self.extra_args.extend(["--serial", args.serial])

        self.root = tk.Tk()
        self.root.title("Tobii Eye Tracker 5 — Display Setup & Calibration")
        self.root.configure(bg=BG)
        if args.geometry:
            self.root.overrideredirect(True)
            self.root.geometry(args.geometry)
            size_part = args.geometry.split("+")[0].split("-")[0]
            gw, gh = size_part.split("x", 1)
            self.screen_w, self.screen_h = int(gw), int(gh)
        else:
            self.root.attributes("-fullscreen", True)
            self.screen_w = self.root.winfo_screenwidth()
            self.screen_h = self.root.winfo_screenheight()
        self.root.bind("<Escape>", lambda _e: self.quit())
        self.root.protocol("WM_DELETE_WINDOW", self.quit)

        gcd = math.gcd(self.screen_w, self.screen_h) or 1
        self.aspect_w = self.screen_w / gcd
        self.aspect_h = self.screen_h / gcd

        self.canvas = tk.Canvas(
            self.root,
            width=self.screen_w,
            height=self.screen_h,
            bg=BG,
            highlightthickness=0,
        )
        self.canvas.pack(fill=tk.BOTH, expand=True)

        self.ctl_addr = None if args.no_ctl else args.ctl_addr
        self._suspended_daemon = False
        if self.ctl_addr:
            send_ctl_best_effort(self.binary, self.ctl_addr, "suspend-usb")
            self._suspended_daemon = True

        self.stream = StreamReader(self.binary, self.extra_args)
        self.rpc = CalibrateRpc(self.binary, self.extra_args)
        self._after_id: str | None = None
        self._mode = ""

        # Moving-lines state (normalized X positions), seeded from Linux EDID when available
        self.edid_info = read_linux_edid_mm()
        if self.edid_info and self.edid_info[0] > IS5_GUIDE_WIDTH_MM:
            half_span = (IS5_GUIDE_WIDTH_MM / self.edid_info[0]) * 0.5
            self.left_norm = max(0.05, 0.5 - half_span)
            self.right_norm = min(0.95, 0.5 + half_span)
        else:
            self.left_norm = 0.25
            self.right_norm = 0.75
        self.dragging: str | None = None

        # Calibration state
        self.calib_points = POINTS_BY_COUNT.get(args.points, POINTS_BY_COUNT[7])
        self.calib_index = 0
        self.calib_anim_step = 0
        self.calib_busy = False
        self.calib_status = ""

        # Start requested mode
        if args.mode == "display":
            self.enter_display_setup()
        elif args.mode == "calibrate":
            self.enter_calibration()
        elif args.mode == "verify":
            self.enter_verify()
        else:
            self.enter_positioning()

    def _clear_timers_and_bindings(self) -> None:
        if self._after_id is not None:
            self.root.after_cancel(self._after_id)
            self._after_id = None
        self.canvas.unbind("<ButtonPress-1>")
        self.canvas.unbind("<B1-Motion>")
        self.canvas.unbind("<ButtonRelease-1>")
        self.root.unbind("<space>")
        self.root.unbind("<Return>")
        self.root.unbind("<Left>")
        self.root.unbind("<Right>")
        self.root.unbind("<a>")
        self.root.unbind("<d>")
        self.root.unbind("<r>")
        self.root.unbind("<s>")

    def _draw_button(self, cx: float, cy: float, text: str, bg_col: str, tag: str, w: int = 210, h: int = 44):
        x0, y0 = cx - w / 2, cy - h / 2
        x1, y1 = cx + w / 2, cy + h / 2
        self.canvas.create_rectangle(x0, y0, x1, y1, fill=bg_col, outline="", tags=(tag,))
        self.canvas.create_text(cx, cy, text=text, fill=BG if bg_col != "#21262d" else FG,
                                font=("Sans", 12, "bold"), tags=(tag,))

    def _tick(self, delay_ms: int, fn) -> None:
        self._after_id = self.root.after(delay_ms, fn)

    # ── Step 1: Eye Positioning ──────────────────────────────────────────────
    def enter_positioning(self) -> None:
        self._clear_timers_and_bindings()
        self.rpc.close()
        self._mode = "positioning"
        self.stream.start()
        self.root.bind("<space>", lambda _e: self.enter_display_setup())
        self.root.bind("<Return>", lambda _e: self.enter_display_setup())
        self.canvas.bind("<ButtonPress-1>", self._on_positioning_click)
        self._render_positioning()

    def _on_positioning_click(self, ev) -> None:
        cx, cy = self.screen_w / 2, self.screen_h * 0.80
        if abs(ev.x - cx) <= 120 and abs(ev.y - cy) <= 24:
            self.enter_display_setup()

    def _render_positioning(self) -> None:
        if self._mode != "positioning":
            return
        self.canvas.delete("all")
        ev = self.stream.drain_latest()
        w, h = self.screen_w, self.screen_h
        self.canvas.create_text(w / 2, h * 0.12, text="Step 1 / 4 — Eye Positioning",
                                fill=FG, font=("Sans", 24, "bold"))
        self.canvas.create_text(w / 2, h * 0.18,
                                text="Sit comfortably so both eyes are centered in the box at ~50–75 cm.",
                                fill=MUTED, font=("Sans", 13))

        bx0, by0 = w * 0.30, h * 0.28
        bx1, by1 = w * 0.70, h * 0.66
        self.canvas.create_rectangle(bx0, by0, bx1, by1, outline=MUTED, width=2)

        status_text = "Waiting for tracking data..."
        status_col = WARN_COLOR
        if self.stream.last_error:
            status_text = f"tobii5d error: {self.stream.last_error}"
            status_col = ERR_COLOR
        elif ev:
            lv = ev.get("left_eye_valid", False)
            rv = ev.get("right_eye_valid", False)
            ltb = ev.get("left_eye_trackbox")
            rtb = ev.get("right_eye_trackbox")
            lo = ev.get("left_eye_origin")
            ro = ev.get("right_eye_origin")
            z_vals = [p["z"] for p in (lo, ro) if p and "z" in p]
            z_cm = (sum(z_vals) / len(z_vals)) / 10.0 if z_vals else None
            if lv and rv:
                status_col = OK_COLOR if (z_cm is None or 45 <= z_cm <= 80) else WARN_COLOR
                dist_str = f"{z_cm:.0f} cm" if z_cm is not None else "ok"
                status_text = f"Both eyes detected  |  Distance: {dist_str}"
            elif lv or rv:
                status_col = WARN_COLOR
                status_text = "Only one eye detected — adjust position"
            else:
                status_col = ERR_COLOR
                status_text = "Eyes not detected — check tracker & lighting"

            for tb, valid in ((ltb, lv), (rtb, rv)):
                if tb and valid:
                    px = bx0 + (1.0 - max(0.0, min(1.0, tb["x"]))) * (bx1 - bx0)
                    py = by0 + (1.0 - max(0.0, min(1.0, tb["y"]))) * (by1 - by0)
                    self.canvas.create_oval(px - 18, py - 18, px + 18, py + 18, fill=status_col, outline=FG, width=2)

        self.canvas.create_text(w / 2, h * 0.72, text=status_text, fill=status_col, font=("Sans", 14, "bold"))
        self._draw_button(w / 2, h * 0.80, "Next: Display Setup (Space)", ACCENT, "next", w=260)
        self.canvas.create_text(w / 2, h * 0.88, text="Press Esc to quit", fill=MUTED, font=("Sans", 11))
        self._tick(50, self._render_positioning)

    # ── Step 2: Display Setup (Moving Lines) ─────────────────────────────────
    def enter_display_setup(self) -> None:
        self._clear_timers_and_bindings()
        self.stream.stop()
        self._mode = "display"
        self.canvas.bind("<ButtonPress-1>", self._on_display_press)
        self.canvas.bind("<B1-Motion>", self._on_display_drag)
        self.canvas.bind("<ButtonRelease-1>", lambda _e: setattr(self, "dragging", None))
        self.root.bind("<Left>", lambda _e: self._nudge_lines(-0.005, 0.005))
        self.root.bind("<Right>", lambda _e: self._nudge_lines(0.005, -0.005))
        self.root.bind("<a>", lambda _e: self._nudge_lines(-0.005, -0.005))
        self.root.bind("<d>", lambda _e: self._nudge_lines(0.005, 0.005))
        self.root.bind("<Return>", lambda _e: self._save_display_and_next())
        self.root.bind("<s>", lambda _e: self.enter_calibration())
        self._render_display_setup()

    def _nudge_lines(self, dl: float, dr: float) -> None:
        nl = max(0.02, min(self.right_norm - 0.05, self.left_norm + dl))
        nr = min(0.98, max(nl + 0.05, self.right_norm + dr))
        self.left_norm, self.right_norm = nl, nr
        self._render_display_setup()

    def _on_display_press(self, ev) -> None:
        w, h = self.screen_w, self.screen_h
        if abs(ev.x - (w / 2 - 130)) <= 115 and abs(ev.y - h * 0.42) <= 24:
            self._save_display_and_next()
            return
        if abs(ev.x - (w / 2 + 130)) <= 115 and abs(ev.y - h * 0.42) <= 24:
            self.enter_calibration()
            return
        lx = self.left_norm * w
        rx = self.right_norm * w
        if abs(ev.x - lx) <= abs(ev.x - rx):
            self.dragging = "left"
        else:
            self.dragging = "right"
        self._on_display_drag(ev)

    def _on_display_drag(self, ev) -> None:
        if not self.dragging:
            return
        nx = max(0.02, min(0.98, ev.x / self.screen_w))
        if self.dragging == "left":
            self.left_norm = min(nx, self.right_norm - 0.05)
        else:
            self.right_norm = max(nx, self.left_norm + 0.05)
        self._render_display_setup()

    def _save_display_and_next(self) -> None:
        width_mm, height_mm, offset_x_mm = compute_display_mm(
            self.left_norm, self.right_norm, self.aspect_w, self.aspect_h
        )
        cmd = [
            self.binary,
            *self.extra_args,
            "display",
            "set",
            "--width-mm", f"{width_mm:.2f}",
            "--height-mm", f"{height_mm:.2f}",
            "--offset-x-mm", f"{offset_x_mm:.2f}",
            "--bottom-mm", f"{IS5_DEFAULT_BOTTOM_MM:.2f}",
            "--tilt-deg", f"{IS5_DEFAULT_TILT_DEG:.2f}",
        ]
        res = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if res.returncode != 0:
            self.calib_status = f"Display save failed: {res.stderr.strip() or res.stdout.strip()}"
            self._render_display_setup()
            return
        self.calib_status = ""
        self.enter_calibration()

    def _render_display_setup(self) -> None:
        self.canvas.delete("all")
        w, h = self.screen_w, self.screen_h
        lx = self.left_norm * w
        rx = self.right_norm * w
        width_mm, height_mm, offset_x_mm = compute_display_mm(
            self.left_norm, self.right_norm, self.aspect_w, self.aspect_h
        )

        # Two vertical white alignment lines extending to the bottom bezel
        self.canvas.create_line(lx, 0, lx, h, fill="#ffffff", width=3)
        self.canvas.create_line(rx, 0, rx, h, fill="#ffffff", width=3)
        self.canvas.create_polygon(lx - 10, h - 24, lx + 10, h - 24, lx, h - 4, fill=ACCENT)
        self.canvas.create_polygon(rx - 10, h - 24, rx + 10, h - 24, rx, h - 4, fill=ACCENT)

        self.canvas.create_text(w / 2, h * 0.16, text="Step 2 / 4 — Display Setup (Moving Lines)",
                                fill=FG, font=("Sans", 24, "bold"))
        self.canvas.create_text(
            w / 2, h * 0.22,
            text="Drag the two vertical lines (or Left/Right to resize, A/D to shift) onto the two white markers on the Tobii Eye Tracker 5 (252 mm apart).",
            fill=MUTED, font=("Sans", 13),
        )
        edid_hint = ""
        if self.edid_info:
            ew, eh, conn = self.edid_info
            edid_hint = f"  |  EDID ({conn}): {ew:.0f} x {eh:.0f} mm"
        self.canvas.create_text(
            w / 2, h * 0.31,
            text=f"Estimated screen: {width_mm:.0f} x {height_mm:.0f} mm  |  Horizontal offset: {offset_x_mm:+.1f} mm{edid_hint}",
            fill=ACCENT, font=("Sans", 14, "bold"),
        )
        self._draw_button(w / 2 - 130, h * 0.42, "Save & Continue (Enter)", OK_COLOR, "save", w=230)
        self._draw_button(w / 2 + 130, h * 0.42, "Skip (S)", "#21262d", "skip", w=210)
        if self.calib_status:
            self.canvas.create_text(w / 2, h * 0.50, text=self.calib_status, fill=ERR_COLOR, font=("Sans", 12))
        self.canvas.create_text(w / 2, h * 0.90, text="Press Esc to quit", fill=MUTED, font=("Sans", 11))

    # ── Step 3: Eye Calibration ──────────────────────────────────────────────
    def enter_calibration(self) -> None:
        self._clear_timers_and_bindings()
        self.stream.stop()
        self._mode = "calibrate"
        self.calib_index = 0
        self.calib_anim_step = 0
        self.calib_busy = False
        self.calib_status = "Starting calibration..."
        self._render_calibration_frame()
        try:
            self.rpc.open()
            resp = self.rpc.call({"cmd": "start", "per_eye": bool(self.args.per_eye)})
            if not resp.get("ok"):
                raise RuntimeError(resp.get("error", "start failed"))
            resp = self.rpc.call({"cmd": "clear"})
            if not resp.get("ok"):
                raise RuntimeError(resp.get("error", "clear failed"))
        except Exception as exc:
            self.calib_status = f"Calibration failed to start: {exc}"
            self.rpc.close()
            self._render_calibration_error()
            return
        self.calib_status = "Follow the shrinking dot with your eyes"
        self._tick(30, self._step_calibration_anim)

    def _render_calibration_error(self) -> None:
        self.canvas.delete("all")
        w, h = self.screen_w, self.screen_h
        self.canvas.create_text(w / 2, h * 0.45, text=self.calib_status, fill=ERR_COLOR, font=("Sans", 15, "bold"))
        self.canvas.create_text(w / 2, h * 0.53, text="Press R to retry or Esc to quit", fill=MUTED, font=("Sans", 12))
        self.root.bind("<r>", lambda _e: self.enter_calibration())

    def _render_calibration_frame(self, radius: float = 28.0, color: str = ACCENT) -> None:
        self.canvas.delete("all")
        w, h = self.screen_w, self.screen_h
        if self.calib_index < len(self.calib_points):
            px, py = self.calib_points[self.calib_index]
            cx, cy = px * w, py * h
            self.canvas.create_oval(cx - radius, cy - radius, cx + radius, cy + radius,
                                    fill="", outline=color, width=3)
            self.canvas.create_oval(cx - 5, cy - 5, cx + 5, cy + 5, fill="#ffffff", outline="")
        self.canvas.create_text(
            w / 2, 36,
            text=f"Step 3 / 4 — Calibration ({min(self.calib_index + 1, len(self.calib_points))}/{len(self.calib_points)})  —  {self.calib_status}",
            fill=MUTED, font=("Sans", 12),
        )

    def _step_calibration_anim(self) -> None:
        if self._mode != "calibrate":
            return
        if self.calib_index >= len(self.calib_points):
            self._finish_calibration()
            return
        total_steps = 30  # ~900 ms fixation dwell at 30 ms per step
        if self.calib_anim_step < total_steps:
            t = self.calib_anim_step / total_steps
            radius = 34.0 - 24.0 * t
            self._render_calibration_frame(radius=radius, color=ACCENT)
            self.calib_anim_step += 1
            self._tick(30, self._step_calibration_anim)
            return

        px, py = self.calib_points[self.calib_index]
        self._render_calibration_frame(radius=10.0, color=WARN_COLOR)
        self.root.update_idletasks()
        try:
            resp = self.rpc.call({
                "cmd": "collect",
                "x": px,
                "y": py,
                "per_eye": bool(self.args.per_eye),
            })
            if not resp.get("ok"):
                raise RuntimeError(resp.get("error", "collect failed"))
        except Exception as exc:
            self.calib_status = f"Point {self.calib_index + 1} failed: {exc}"
            self.rpc.close()
            self._render_calibration_error()
            return

        self._render_calibration_frame(radius=14.0, color=OK_COLOR)
        self.calib_index += 1
        self.calib_anim_step = 0
        self._tick(220, self._step_calibration_anim)

    def _finish_calibration(self) -> None:
        self.calib_status = "Computing & saving calibration..."
        self._render_calibration_frame()
        self.root.update_idletasks()
        try:
            resp = self.rpc.call({"cmd": "compute", "per_eye": bool(self.args.per_eye)})
            if not resp.get("ok"):
                raise RuntimeError(resp.get("error", "compute failed"))
            resp = self.rpc.call({"cmd": "stop"})
            if not resp.get("ok"):
                raise RuntimeError(resp.get("error", "stop failed"))
            if self.args.profile:
                resp = self.rpc.call({"cmd": "save", "name": self.args.profile})
                if not resp.get("ok"):
                    raise RuntimeError(resp.get("error", "save failed"))
        except Exception as exc:
            self.calib_status = f"Compute/save failed: {exc}"
            self.rpc.close()
            self._render_calibration_error()
            return
        self.rpc.close()
        self.enter_verify()

    # ── Step 4: Live Gaze Verification ───────────────────────────────────────
    def enter_verify(self) -> None:
        self._clear_timers_and_bindings()
        self.rpc.close()
        self._mode = "verify"
        self.stream.start()
        self.root.bind("<r>", lambda _e: self.enter_calibration())
        self.canvas.bind("<ButtonPress-1>", self._on_verify_click)
        self._render_verify()

    def _on_verify_click(self, ev) -> None:
        w, h = self.screen_w, self.screen_h
        if abs(ev.x - (w / 2 - 120)) <= 105 and abs(ev.y - h * 0.88) <= 24:
            self.enter_calibration()
        elif abs(ev.x - (w / 2 + 120)) <= 105 and abs(ev.y - h * 0.88) <= 24:
            self.quit()

    def _render_verify(self) -> None:
        if self._mode != "verify":
            return
        self.canvas.delete("all")
        w, h = self.screen_w, self.screen_h
        self.canvas.create_text(w / 2, 36, text="Step 4 / 4 — Live Gaze Verification",
                                fill=FG, font=("Sans", 18, "bold"))
        for tx, ty in VERIFY_TARGETS:
            cx, cy = tx * w, ty * h
            self.canvas.create_oval(cx - 18, cy - 18, cx + 18, cy + 18, outline=MUTED, width=2)
            self.canvas.create_oval(cx - 3, cy - 3, cx + 3, cy + 3, fill=FG, outline="")

        ev = self.stream.drain_latest()
        if ev and ev.get("gaze_valid") and ev.get("gaze_point"):
            gx, gy = ev["gaze_point"]
            px = max(0.0, min(1.0, gx)) * w
            py = max(0.0, min(1.0, gy)) * h
            self.canvas.create_oval(px - 26, py - 26, px + 26, py + 26, outline=OK_COLOR, width=3)
            self.canvas.create_line(px - 10, py, px + 10, py, fill=OK_COLOR, width=2)
            self.canvas.create_line(px, py - 10, px, py + 10, fill=OK_COLOR, width=2)

        self._draw_button(w / 2 - 120, h * 0.88, "Recalibrate (R)", "#21262d", "recal", w=200)
        self._draw_button(w / 2 + 120, h * 0.88, "Done (Esc)", OK_COLOR, "done", w=200)
        self._tick(33, self._render_verify)

    def quit(self) -> None:
        self._clear_timers_and_bindings()
        self.stream.stop()
        self.rpc.close()
        if self._suspended_daemon and self.ctl_addr:
            send_ctl_best_effort(self.binary, self.ctl_addr, "resume-usb")
            self._suspended_daemon = False
        self.root.destroy()

    def run(self) -> None:
        self.root.mainloop()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Fullscreen Display Setup & Eye Calibration wizard for Tobii Eye Tracker 5 on Linux."
    )
    parser.add_argument("--tobii5d", default=None, help="Path to tobii5d binary.")
    parser.add_argument("--pid", default=None, help="Optional USB PID filter in hex (e.g. 0x0313).")
    parser.add_argument("--serial", default=None, help="Optional USB serial number filter.")
    parser.add_argument("--profile", default="default", help="Profile name to save after calibration.")
    parser.add_argument("--mode", choices=["wizard", "display", "calibrate", "verify"], default="wizard")
    parser.add_argument("--points", type=int, choices=[5, 6, 7, 9], default=7)
    parser.add_argument("--geometry", default=None, help="Explicit WxH+X+Y geometry for multi-monitor setups.")
    parser.add_argument("--ctl-addr", default="127.0.0.1:4244", help="Daemon UDP control address for suspend-usb/resume-usb.")
    parser.add_argument("--no-ctl", action="store_true", help="Do not send suspend-usb/resume-usb to a running tobii5d daemon.")
    return parser.parse_args()


def main() -> int:
    app = TobiiWizardApp(parse_args())
    app.run()
    return 0


if __name__ == "__main__":
    sys.exit(main())
