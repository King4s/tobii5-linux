# Euro Truck Simulator 2 (ETS2) & American Truck Simulator (ATS) Guide

This guide covers **Part 2** of `tobii5-linux`: using your **Tobii Eye Tracker 5** in **ETS2** and **ATS** on Linux.

Make sure **Part 1** (`tobii5d` daemon + udev rule) is installed and working first — see the main [README.md](../README.md).

## 1. Start the `tobii5d` Bridge

Both drop-in integrations read the shared **96-byte little-endian `TB5B` UDP bridge** on `127.0.0.1:4243`.

Recommended settings for trucking simulators:

```bash
tobii5d stream \
  --bridge 127.0.0.1:4243 \
  --head-weight 0.75 \
  --gaze-weight 0.25 \
  --deadzone 0.06 \
  --min-cutoff 1.2 \
  --beta 0.02 \
  --auto-center \
  --reconnect
```

You can also run `--bridge 127.0.0.1:4243` and `--opentrack 127.0.0.1:4242` at the same time to compare options side by side.

---

## Option A: Native Linux ETS2 / ATS (`liblinuxtrack.so.0`, No OpenTrack)

Native Linux builds of ETS2 and ATS compile out Tobii SDK support, but they natively `dlopen("liblinuxtrack.so.0")` when TrackIR mode is enabled. Our drop-in shim implements the `liblinuxtrack.so.0` C ABI directly over the `TB5B` bridge.

1. Install the shared library (verified `SONAME: liblinuxtrack.so.0`):
   ```bash
   sudo install -Dm755 liblinuxtrack.so.0 /usr/local/lib/liblinuxtrack.so.0
   sudo ln -sf /usr/local/lib/liblinuxtrack.so.0 /usr/local/lib/liblinuxtrack.so
   sudo ldconfig
   ```
   *(Alternatively, keep `liblinuxtrack.so.0` in a custom directory and set Steam Launch Options to `LD_LIBRARY_PATH=/path/to/dir %command%`.)*

2. Enable TrackIR mode in the game's `config.cfg`:
   - **ETS2:** `~/.local/share/Euro Truck Simulator 2/config.cfg`
   - **ATS:** `~/.local/share/American Truck Simulator/config.cfg`

   Set:
   ```text
   uset g_trackir "1"
   ```

3. Keep `tobii5d stream --bridge 127.0.0.1:4243 ...` running and launch ETS2 or ATS natively.

---

## Option B: Steam Proton ETS2 / ATS (`tobii_gameintegration_x64.dll`, Built-In Tobii Menu)

When running ETS2 or ATS through **Steam Proton**, the Windows binary dynamically loads `bin/win_x64/tobii_gameintegration_x64.dll` and enables the game's built-in **Tobii Eye Tracking** settings menu. Our open-source drop-in DLL implements the MSVC x64 C++ vtables and flat C exports expected by the game and reads live tracking data from `tobii5d` over `127.0.0.1:4243`.

1. Back up the original DLL and copy in our shim:

   **Euro Truck Simulator 2:**
   ```bash
   ETS2_BIN="$HOME/.steam/steam/steamapps/common/Euro Truck Simulator 2/bin/win_x64"
   cp "$ETS2_BIN/tobii_gameintegration_x64.dll" "$ETS2_BIN/tobii_gameintegration_x64.dll.orig"
   cp tobii_gameintegration_x64.dll "$ETS2_BIN/tobii_gameintegration_x64.dll"
   ```

   **American Truck Simulator:**
   ```bash
   ATS_BIN="$HOME/.steam/steam/steamapps/common/American Truck Simulator/bin/win_x64"
   cp "$ATS_BIN/tobii_gameintegration_x64.dll" "$ATS_BIN/tobii_gameintegration_x64.dll.orig"
   cp tobii_gameintegration_x64.dll "$ATS_BIN/tobii_gameintegration_x64.dll"
   ```

   > **Steam library path notes:**
   > - **Flatpak Steam:** replace `$HOME/.steam/steam` with `$HOME/.var/app/com.valvesoftware.Steam/.local/share/Steam`.
   > - **Custom Steam library:** adjust the path to point to your `steamapps/common/<Game>/bin/win_x64` directory.
   > - **Custom bridge port:** if you run `tobii5d` on a non-default `--bridge` address, set `TOBII5_BRIDGE_ADDR=127.0.0.1:<port> %command%` in Steam Launch Options.

2. Keep `tobii5d stream --bridge 127.0.0.1:4243 ...` running on Linux.
3. Launch ETS2 or ATS under **Proton** and enable/configure **Tobii Eye Tracking** inside the game's Controls/Options menu.

*(To restore the original DLL at any time, copy `tobii_gameintegration_x64.dll.orig` back or use Steam's **Verify Integrity of Game Files**.)*

---

## Option C: OpenTrack UDP Fallback (`127.0.0.1:4242`)

If you prefer OpenTrack's own curves, mappings, or hotkeys:

```bash
tobii5d stream --opentrack 127.0.0.1:4242 --auto-center --reconnect
```

In OpenTrack, select **UDP over network (port 4242)** as Input and your preferred Output protocol (e.g., Wine/Proton FreeTrack or LinuxTrack).

---

## Troubleshooting

- **No device found / permission denied:** Re-check the udev rule installation (`linux/99-tobii-eyetracker5.rules`), unplug and replug the tracker, and verify with `tobii5d probe` and `tobii5d info`.
- **Native Linux ETS2/ATS does not pick up `liblinuxtrack.so.0`:** Confirm `SONAME` and linker cache:
  ```bash
  readelf -d /usr/local/lib/liblinuxtrack.so.0 | grep SONAME
  ldconfig -p | grep liblinuxtrack
  ```
  It must report `Library soname: [liblinuxtrack.so.0]`.
- **Proton ETS2/ATS stops seeing the tracker after a game update:** Steam updates and file-integrity checks overwrite `bin/win_x64/tobii_gameintegration_x64.dll` with the stock DLL. Re-copy the shim from the release.
- **View drifts off-center:** Make sure `--auto-center` is passed to `tobii5d`, or trigger recenter via your game's TrackIR/Tobii recenter hotkey.
- **Other games:** Because both shims implement standard interfaces, `liblinuxtrack.so.0` can work with other native LinuxTrack-compatible titles, and `tobii_gameintegration_x64.dll` can be tested with other Proton titles that ship a compatible Tobii Game Integration v7.x DLL.
