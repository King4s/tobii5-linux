#!/usr/bin/env python3
"""Windows Presence Screen Keep-Awake & Pause utility for Tobii Eye Tracker 5.

Works natively alongside the official Tobii Windows service by subscribing to
`tobii_user_presence_subscribe` in `tobii_stream_engine.dll` (zero pip deps).

When you are seated in front of the monitor (`PRESENT`), it calls Win32
`SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)`
so the display stays awake. When you walk away (longer than `--away-timeout`)
or pause (`p` + Enter, or UDP `pause` / `toggle-pause`), it immediately releases
the wake lock so Windows can turn off the screen / sleep normally.
"""

import argparse
import ctypes
import json
import os
import socket
import sys
import threading
import time

DEFAULT_DLL = r"C:\Program Files\Tobii\Tobii EyeX\tobii_stream_engine.dll"

TOBII_ERROR_NO_ERROR = 0
TOBII_ERROR_TIMED_OUT = 2
TOBII_USER_PRESENCE_STATUS_UNKNOWN = 0
TOBII_USER_PRESENCE_STATUS_AWAY = 1
TOBII_USER_PRESENCE_STATUS_PRESENT = 2

ES_SYSTEM_REQUIRED = 0x00000001
ES_DISPLAY_REQUIRED = 0x00000002
ES_CONTINUOUS = 0x80000000

URL_RECEIVER_CB = ctypes.CFUNCTYPE(None, ctypes.c_char_p, ctypes.c_void_p)
PRESENCE_CB = ctypes.CFUNCTYPE(None, ctypes.c_int, ctypes.c_int64, ctypes.c_void_p)


def set_keep_awake(hold: bool) -> None:
    if os.name != "nt":
        return
    flags = ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED if hold else ES_CONTINUOUS
    ctypes.windll.kernel32.SetThreadExecutionState(flags)


def parse_ctl_addr(raw: str) -> tuple[str, int]:
    host, port_s = raw.rsplit(":", 1)
    return host, int(port_s)


def run_stream_engine(args: argparse.Namespace) -> int:
    if not os.path.isfile(args.dll):
        print(f"ERROR: tobii_stream_engine.dll not found at: {args.dll}", file=sys.stderr)
        print("Pass --dll <path> or use `tobii5d.exe stream --keep-awake --presence-only` directly.", file=sys.stderr)
        return 1

    dll = ctypes.CDLL(args.dll)
    dll.tobii_api_create.argtypes = [ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p, ctypes.c_void_p]
    dll.tobii_api_create.restype = ctypes.c_int
    dll.tobii_api_destroy.argtypes = [ctypes.c_void_p]
    dll.tobii_api_destroy.restype = ctypes.c_int
    dll.tobii_enumerate_local_device_urls.argtypes = [ctypes.c_void_p, URL_RECEIVER_CB, ctypes.c_void_p]
    dll.tobii_enumerate_local_device_urls.restype = ctypes.c_int
    dll.tobii_device_create.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int, ctypes.POINTER(ctypes.c_void_p)]
    dll.tobii_device_create.restype = ctypes.c_int
    dll.tobii_device_destroy.argtypes = [ctypes.c_void_p]
    dll.tobii_device_destroy.restype = ctypes.c_int
    dll.tobii_user_presence_subscribe.argtypes = [ctypes.c_void_p, PRESENCE_CB, ctypes.c_void_p]
    dll.tobii_user_presence_subscribe.restype = ctypes.c_int
    dll.tobii_user_presence_unsubscribe.argtypes = [ctypes.c_void_p]
    dll.tobii_user_presence_unsubscribe.restype = ctypes.c_int
    dll.tobii_wait_for_callbacks.argtypes = [ctypes.c_int, ctypes.POINTER(ctypes.c_void_p)]
    dll.tobii_wait_for_callbacks.restype = ctypes.c_int
    dll.tobii_device_process_callbacks.argtypes = [ctypes.c_void_p]
    dll.tobii_device_process_callbacks.restype = ctypes.c_int

    has_pause = hasattr(dll, "tobii_pause_device")
    if has_pause:
        dll.tobii_pause_device.argtypes = [ctypes.c_void_p, ctypes.c_int]
        dll.tobii_pause_device.restype = ctypes.c_int

    api = ctypes.c_void_p()
    rc = dll.tobii_api_create(ctypes.byref(api), None, None)
    if rc != TOBII_ERROR_NO_ERROR:
        print(f"ERROR: tobii_api_create failed (code {rc})", file=sys.stderr)
        return 1

    urls: list[bytes] = []

    @URL_RECEIVER_CB
    def on_url(url_bytes, _user):
        if url_bytes:
            urls.append(bytes(url_bytes))

    device = ctypes.c_void_p()
    subscribed = False
    holding = False
    state_lock = threading.Lock()
    state = {
        "running": True,
        "paused": False,
        "present": False,
        "last_present": 0.0,
    }

    def apply_pause_hardware(paused: bool) -> None:
        if args.pause_leds and has_pause and device.value:
            dll.tobii_pause_device(device, 1 if paused else 0)

    def ctl_loop() -> None:
        if not args.ctl:
            return
        try:
            sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sock.bind(parse_ctl_addr(args.ctl))
            sock.settimeout(0.5)
        except OSError as exc:
            print(f"WARN: could not bind control UDP {args.ctl}: {exc}", file=sys.stderr)
            return
        while state["running"]:
            try:
                data, addr = sock.recvfrom(256)
            except socket.timeout:
                continue
            except OSError:
                break
            cmd = data.decode("utf-8", errors="ignore").strip().lower()
            with state_lock:
                if cmd == "pause":
                    state["paused"] = True
                    apply_pause_hardware(True)
                    resp = {"ok": True, "paused": True}
                elif cmd == "resume":
                    state["paused"] = False
                    apply_pause_hardware(False)
                    resp = {"ok": True, "paused": False}
                elif cmd in ("toggle-pause", "toggle_pause", "toggle"):
                    state["paused"] = not state["paused"]
                    apply_pause_hardware(state["paused"])
                    resp = {"ok": True, "paused": state["paused"]}
                elif cmd == "status":
                    away = 0.0 if state["present"] else max(0.0, time.monotonic() - state["last_present"])
                    resp = {
                        "ok": True,
                        "paused": state["paused"],
                        "present": state["present"],
                        "away_secs": round(away, 1),
                        "holding_awake": holding,
                    }
                else:
                    resp = {"ok": False, "error": f"unknown command '{cmd}'"}
            sock.sendto(json.dumps(resp).encode("utf-8"), addr)
        sock.close()

    def stdin_loop() -> None:
        while state["running"]:
            line = sys.stdin.readline()
            if not line:
                break
            key = line.strip().lower()
            if key in ("p", "pause", "toggle"):
                with state_lock:
                    state["paused"] = not state["paused"]
                    apply_pause_hardware(state["paused"])
                    print(f"[tobii5-win-awake] paused={state['paused']}")
            elif key in ("q", "quit", "exit"):
                state["running"] = False
                break

    try:
        rc = dll.tobii_enumerate_local_device_urls(api, on_url, None)
        if rc != TOBII_ERROR_NO_ERROR or not urls:
            print("ERROR: no Tobii device URL found. Is the Tobii service running?", file=sys.stderr)
            return 1
        target_url = urls[0]
        if args.url:
            target_url = args.url.encode("utf-8")

        rc = dll.tobii_device_create(api, target_url, 2, ctypes.byref(device))
        if rc != TOBII_ERROR_NO_ERROR:
            print(f"ERROR: tobii_device_create failed (code {rc})", file=sys.stderr)
            return 1

        @PRESENCE_CB
        def on_presence(status, _ts_us, _user):
            with state_lock:
                if status == TOBII_USER_PRESENCE_STATUS_PRESENT:
                    if not state["present"] and args.verbose:
                        print("[tobii5-win-awake] presence=PRESENT")
                    state["present"] = True
                    state["last_present"] = time.monotonic()
                elif status in (TOBII_USER_PRESENCE_STATUS_AWAY, TOBII_USER_PRESENCE_STATUS_UNKNOWN):
                    if state["present"] and args.verbose:
                        print("[tobii5-win-awake] presence=AWAY")
                    state["present"] = False

        rc = dll.tobii_user_presence_subscribe(device, on_presence, None)
        if rc != TOBII_ERROR_NO_ERROR:
            print(f"ERROR: tobii_user_presence_subscribe failed (code {rc})", file=sys.stderr)
            return 1
        subscribed = True

        print(f"tobii5-win-awake running on {target_url.decode(errors='ignore')} (away-timeout={args.away_timeout}s)")
        print("Type 'p' + Enter to toggle pause, 'q' + Enter (or Ctrl+C) to quit.")
        if args.ctl:
            print(f"Control UDP listening on {args.ctl} (pause | resume | toggle-pause | status)")

        threading.Thread(target=ctl_loop, daemon=True).start()
        if sys.stdin and not sys.stdin.closed:
            threading.Thread(target=stdin_loop, daemon=True).start()

        dev_arr = (ctypes.c_void_p * 1)(device)
        while state["running"]:
            wrc = dll.tobii_wait_for_callbacks(1, dev_arr)
            if wrc == TOBII_ERROR_NO_ERROR:
                dll.tobii_device_process_callbacks(device)
            elif wrc != TOBII_ERROR_TIMED_OUT:
                time.sleep(0.2)

            with state_lock:
                now = time.monotonic()
                if state["paused"]:
                    should_hold = False
                elif state["present"]:
                    should_hold = True
                else:
                    should_hold = (state["last_present"] > 0.0) and ((now - state["last_present"]) < args.away_timeout)

            if should_hold != holding:
                holding = should_hold
                set_keep_awake(holding)
                if args.verbose:
                    print(f"[tobii5-win-awake] screen_keep_awake={holding}")
    except KeyboardInterrupt:
        pass
    finally:
        state["running"] = False
        set_keep_awake(False)
        if subscribed and device.value:
            dll.tobii_user_presence_unsubscribe(device)
        if device.value:
            if args.pause_leds and has_pause:
                dll.tobii_pause_device(device, 0)
            dll.tobii_device_destroy(device)
        if api.value:
            dll.tobii_api_destroy(api)
    return 0


def parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="Keep the Windows display awake using Tobii Eye Tracker 5 User Presence (with pause support)."
    )
    p.add_argument("--dll", default=DEFAULT_DLL, help="Path to tobii_stream_engine.dll.")
    p.add_argument("--url", default=None, help="Explicit Tobii device URL (defaults to first detected tracker).")
    p.add_argument("--away-timeout", type=float, default=10.0, help="Seconds after leaving before allowing sleep.")
    p.add_argument("--ctl", default="127.0.0.1:4245", help="Localhost UDP control endpoint (empty to disable).")
    p.add_argument("--pause-leds", action="store_true", help="Also call tobii_pause_device when paused.")
    p.add_argument("--verbose", action="store_true", help="Print presence and wake-lock transitions.")
    return p.parse_args()


if __name__ == "__main__":
    sys.exit(run_stream_engine(parse_args()))
