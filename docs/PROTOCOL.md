# Tobii Eye Tracker 5 (`IS5LEYETRACKER5`) USB Wire Protocol Specification

Reverse-engineered (read-only) from the installed Windows driver binaries:
- `TobiiVirtualDevice.exe` (SHA-256 `fb6fb103135c4f656794605f5ce645eddfa82cc146bf477c225b2d4c662c9449`)
- `platform_runtime_IS5LEYETRACKER5_service.exe` (SHA-256 `0f13b1f1cfa4ca9bb6f02580e7c3780eb455057ab210fcac186ac61fe82dc469`)
- `tobii_generic.inf` (DriverVer `06/23/2020,2.5.0.5602`)

---

## 1. USB Hardware Identification & Interfaces

From `tobii_generic.inf` and local device enumeration:
- **Vendor ID (`idVendor`):** `0x2104` (Tobii AB)
- **Primary Product ID (`idProduct`):** `0x0313` — Tobii Eye Tracker 5 (`IS5FF`, composite device)
  - `MI_00`: `EyeChip` (WinUSB interface `0`, bulk IN + bulk OUT + vendor control transfers)
  - `MI_01`: `Tobii Hello Sensor` (standard UVC IR camera)
- **Sibling PIDs listed in `tobii_generic.inf` (`MI_00` / base):**
  `0x0102`, `0x0127`, `0x0307`, `0x0308`, `0x0309`, `0x0311`, `0x0312`, `0x0314`, `0x0318`.

### USB Pipe Policies & Endpoints
Observed in `TobiiVirtualDevice.exe` (`FUN_1400083c0`), `platform_runtime_IS5LEYETRACKER5_service.exe` (`FUN_1403b4536`, `FUN_1403b5040`, `FUN_1402d3490`), and `lsusb -v`:
- On `IS5LEYETRACKER5` (`0x2104:0x0313`), Interface `0` (`MI_00`) exposes 3 Bulk endpoints (`wMaxPacketSize = 512`):
  - `0x83` (Bulk IN): SCP/TTP incoming telemetry & responses.
  - `0x04` (Bulk OUT): auxiliary bulk OUT endpoint.
  - `0x05` (Bulk OUT): **SCP/TTP command channel** (confirmed in `FUN_1402d3490` calling `FUN_1403b44d0(..., 5, ...)`).
- Bulk OUT timeout (`PIPE_TRANSFER_TIMEOUT` = `3`): `3000 ms` in service runtime (`5000 ms` in `TobiiVirtualDevice.exe`).
- Bulk IN uses `RAW_IO` (`7`) = `1` with multi-buffer async reads (up to 4 pending buffers in `FUN_1402d2f79`).

---

## 2. SCP Control Transfers (Vendor Interface Requests)

All control transfers use `bmRequestType` targeting **Vendor / Interface**:
- Host-to-Device (`OUT`): `0x41` (`LIBUSB_REQUEST_TYPE_VENDOR | LIBUSB_RECIPIENT_INTERFACE | OUT`)
- Device-to-Host (`IN`): `0xC1` (`LIBUSB_REQUEST_TYPE_VENDOR | LIBUSB_RECIPIENT_INTERFACE | IN`)

| Direction | `bmRequestType` | `bRequest` | `wValue` | `wIndex` | `wLength` | Purpose & Evidence |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| OUT | `0x41` | `0x30` | `0x0000` | `0x0000` | `24` | SCP info query (`FUN_14000a820`, `FUN_1402d4410`). Payload: 6 × LE `u32` `[1, 0, 1, 4, 0, 0]`. |
| IN | `0xC1` | `0x30` | `0x0000` | `0x0000` | `512` | SCP info response (`FUN_14000a820`, `FUN_1402d4410`). 24-byte header followed by `\n`-delimited `key=value` lines (e.g. `/hw/platformtype=...`). |
| OUT | `0x41` | `0x31` | `0x0000` | `0x0000` | `0` | SCP transport reset / mode init (`FUN_1402d2f79` @ `0x1402d3221`). |
| OUT | `0x41` | `0x41` | `channel_id` | `0x0000` | `0` | Open SCP bulk channel (`0..11`) (`FUN_1402d3270`). |
| OUT | `0x41` | `0x42` | `channel_id` | `0x0000` | `0` | Close SCP bulk channel (`FUN_1402d3980`). |
| OUT | `0x41` | `0x45` | `0x0001` | `0x0000` | `22` | SCP hardware timestamp latch (`FUN_1402d4090`). |
| IN | `0xC1` | `0x45` | `0x0001` | `0x0000` | `22` | SCP hardware timestamp read (`FUN_1402d4090`). |
| IN | `0xC1` | `0x46` | `0x0001` | `0x0000` | `8` | SCP status / sync read (`FUN_1402d4090`). |

---

## 3. SCP Bulk Channel Framing (`FUN_1402d3490` / `FUN_1402d3740`)

Data carried over the USB Bulk OUT and Bulk IN endpoints is wrapped in an **8-byte Little-Endian SCP framing header** multiplexing up to 12 logical channels (`0..11`).

### Bulk OUT Packet (`FUN_1402d3490`)
```text
Offset  Size  Endian  Field
0x00    2     LE      channel_id      (u16, e.g. 0x0000)
0x02    2     LE      reserved        (0x0000)
0x04    4     LE      payload_len     (u32, byte length of TTP bytes following header)
0x08    N     -       payload         (TTP stream bytes; max chunk 0x0FF7 = 4087 bytes,
                                       adjusted by -1 if (payload_len & 0x1FF) == 0)
```

### Bulk IN Packet (`FUN_1402d3740`)
```text
Offset  Size  Endian  Field
0x00    4     LE      channel_mask    (u32 bitmask: (1 << channel_id), e.g. 0x00000001)
0x04    4     LE      total_len       (u32, INCLUDES the 8-byte header; payload_len = total_len - 8)
0x08    N     -       payload         (TTP stream bytes for matching channel(s))
```

---

## 4. TTP Wire Framing (`FUN_1403af650`, `FUN_1403afc40`, `FUN_1402cb510`)

Inside an SCP channel byte stream, messages use the **Tobii Transport Protocol (TTP)**. Every header integer and TLV integer/fixed-point field is **Big-Endian**.

### 24-Byte TTP Header + Optional `0x0000` Payload Prefix
```text
Offset  Size  Endian  Field
0x00    4     BE      msg_type        'Q' (0x51)=Request, 'R' (0x52)=Response, 'S' (0x53)=Stream,
                                      'N' (0x4E)=Notify, 'L' (0x4C)=Log, 'C' (0x43)=Control
0x04    4     BE      seq_id          Monotonically increasing transaction ID (u32)
0x08    4     BE      flags           0x00000000 on requests
0x0C    4     BE      opcode          Command opcode (for 'Q'/'R') or Stream/Notify ID (for 'S'/'N')
0x10    4     BE      status          0 on request / success; 0x200004xx / 0x200005xx on error
0x14    4     BE      payload_len     0 if empty; otherwise (2 + tlv_bytes_len)
---------------------------------------------------------------------------
0x18    2     -       prefix          0x00, 0x00 (verified at 0x18..0x19 in FUN_1403afb50 & FUN_1403af650)
0x1A    M     -       tlv_bytes       M = payload_len - 2 (present only when payload_len > 0)
```

---

## 5. TLV Encoding (`FUN_1403af8f0`..`FUN_1403b0a40`, `FUN_1403afd10`..`FUN_1403afd20`)

Each TLV item is encoded as:
```text
[type: u8] [length: u32 BE] [value: length bytes]
```
Note: `type = 0x14` (string) and `type = 0x15` (blob) place an inner `u32 BE` byte-count inside `value`, so `length = inner_len + 4` (`FUN_1403b0880`, `FUN_1403af8f0`).

| Type ID | Name | `length` | Value Layout (Big-Endian) | Evidence |
| :--- | :--- | :--- | :--- | :--- |
| `0x01` | `u32_a` / bool | `4` | `u32` BE | `FUN_1403af9f0`, `FUN_1403b0780` |
| `0x02` | `u32` / enum | `4` | `u32` BE | `FUN_1403afa30`, `FUN_1403afd10` |
| `0x03` | `fixed32` | `4` | `i32` BE × `1 / 65536.0` (`Q16.16` -> `f32`) | `FUN_1403afe10`, `FUN_1403af940` |
| `0x04` | `fixed64` | `8` | `i64` BE × `1 / 2^42` (`Q22.42` -> `f64`) | `FUN_1403afea0`, `FUN_1403b0580` |
| `0x05` | `tag` / `struct` | `4` | `u32` BE tag (e.g. `0x00020BB9` col tag, `0x00031F41` vec3d, `0x00031F42` vec3f, `0x00073390` eye struct, `(count+1)<<16 \| 0x0100` array header, `0x1770` + `(fields<<16)` column meta) | `FUN_1403b0700`, `FUN_1403af900`, `FUN_1403af980` |
| `0x06` | `u64` | `8` | `u64` BE (microsecond timestamp) | `FUN_1403afa00` |
| `0x07` | `i64` | `8` | `i64` BE | `FUN_1403afa50` |
| `0x14` | `string` | `4 + N` | `[u32 BE len = N][N UTF-8 bytes]` | `FUN_1403b0880` |
| `0x15` | `blob` | `4 + N` | `[u32 BE len = N][N bytes]` | `FUN_1403af8f0` |
| `0x17` | `u32_array` | `4 + 4*N` | `[u32 BE count = N][u32 BE elem_0]...[elem_{N-1}]` | `FUN_1403afd20` |

### Composite Value Encodings
- **Vec3 (`0x00031F41`):** `[tag 0x05: 0x00031F41]` followed by 3 × `0x04` (`fixed64` Q22.42) (`FUN_1403af9c0`).
- **Vec3 (`0x00031F42`):** `[tag 0x05: 0x00031F42]` followed by 3 × `0x03` (`fixed32` Q16.16) (`FUN_1403af9d0`).
- **Stream Column Entry:** `[tag 0x05: 0x00020BB9]`, `[0x02: col_id: u32 BE]`, followed by column value TLV (`FUN_1403afa60`).

---

## 6. Session Lifecycle, PPU Unlock & Command Opcodes

### Startup Sequence (`FUN_1402bc2b0` — `tracker_usb_ttp_t::initialize`)
1. Open WinUSB interface `0`, read descriptor + string descriptor `3` (`FUN_1403b42e0`).
2. Send SCP info query (`0x41/0x30` + `0xC1/0x30`), send `0x41/0x31` if platform mismatch (`FUN_1402d2f79`).
3. Open SCP channel `0` (`0x41/0x41`, `wValue=0`).
4. **`protocol_upgrade` (opcode `1000` = `0x03E8`, `FUN_1402be6d0`):**
   - Request TLV: `[0x17]` array of supported protocol versions `[0x10000 .. 0x10008]`.
   - Response TLV: `u32` negotiated protocol version (tag `0`).
5. **`unlock_ppu` (opcode `0x0640` = `1600`, `FUN_1402c0810`):**
   - Request: empty payload.
   - Response: `[u32 state, u32 realm_id, u32 auth_status]`.
   - If `state != 0` and `auth_status == 0`: calls **`open_realm_salt`** using the built-in 32-byte consumer key `"aaaaaaaabbbbbbbbccccccccdddddddd"` (`0x1412ba7f8`):
     - Step A (`0x076C` = `1900`, `FUN_1402c4600`): requests challenge salt (`[0x02: realm_id, 0x17: flags]`), receives `[u32 key_id, u32 realm_id, blob salt]`.
     - Step B (`FUN_1402c0ef0`): computes **HMAC-MD5** (`ipad = 0x36*64`, `opad = 0x5c*64` at `0x1410b0610`/`0x1410b0620`) with key = `"aaaaaaaabbbbbbbbccccccccdddddddd"` over `salt` -> 16-byte digest.
     - Step C (`0x0776` = `1910`, `FUN_1402c47f0`): sends `[0x02: key_id, 0x02: realm_id, 0x15: digest_16]` to unlock the realm.

### Core Command Opcodes (`FUN_1402c3c50`, `FUN_1402c71b0`, `FUN_1402c72a0`)

| Command | Opcode | Request TLVs | Response Fields (`FUN_1402c3c50`) |
| :--- | :--- | :--- | :--- |
| `protocol_upgrade` | `1000` (`0x03E8`) | `0x17` `[0x10000..0x10008]` | `u32` negotiated version |
| `unlock_ppu` | `1600` (`0x0640`) | *(none)* | `u32` state, `u32` realm, `u32` status |
| `open_realm_salt` (challenge) | `1900` (`0x076C`) | `0x02` realm, `0x17` flags | `u32`, `u32`, `blob` salt |
| `open_realm_salt` (verify) | `1910` (`0x0776`) | `0x02`, `0x02`, `0x15` 16B HMAC-MD5 | status |
| `calibration_start` | `1010` (`0x03F2`) | *(none)* | status (`FUN_1402c5120`) |
| `calibration_start_per_eye` | `1011` (`0x03F3`) | `0x02` eye_mask (`1`/`2`/`3`) | status (`FUN_1402c5140`) |
| `calibration_stop` | `1020` (`0x03FC`) | *(none)* | status (`FUN_1402c5200`) |
| `calibration_collect_data_2d` | `1030` (`0x0406`) | `0x04` x, `0x04` y, `0x02` `3` | status (`FUN_1402c4a20`) |
| `calibration_add_point_per_eye` | `1032` (`0x0408`) | `0x04` x, `0x04` y, `0x02` eye_mask | `u32` eyes_mask (`FUN_1402c4c70`) |
| `calibration_clear` | `1060` (`0x0424`) | *(none)* | status (`FUN_1402c4dc0`) |
| `calibration_compute_and_apply` | `1070` (`0x042E`) | *(none)* | status (`FUN_1402c4d80`) |
| `calibration_compute_and_apply_per_eye` | `1071` (`0x042F`) | *(none)* | `u32` eyes_mask (`FUN_1402c4da0`) |
| `calibration_discard_data_2d` | `1080` (`0x0438`) | `0x04` x, `0x04` y, `0x02` `3` | status (`FUN_1402c4e00`) |
| `calibration_retrieve` | `1100` (`0x044C`) | *(none)* | `0x15` blob (`FUN_1402c4de0`) |
| `calibration_apply` | `1110` (`0x0456`) | `0x15` blob | status (`FUN_1402c5050`) |
| `get_calibration_stimulus_pts` | `1120` (`0x0460`) | *(none)* | stimulus point list (`FUN_1402c5bb0`) |
| `enumerate_stream_types` | `1200` (`0x04B0`) | *(none)* | stream type descriptors (`0x0E`) |
| `stream_subscribe` | `1220` (`0x04C4`) | `0x02` stream_id, `0x17` cols | status |
| `stream_unsubscribe` | `1230` (`0x04CE`) | `0x02` stream_id | status |
| `get_track_box` | `1400` (`0x0578`) | *(none)* | 8 × `vec3` (`0x31F41`) corners |
| `get_device_info` | `1420` (`0x058C`) | *(none)* | 4 × `string` (`serial`, `model`, `generation`, `fw_version`) |
| `get_display_area` | `1430` (`0x0596`) | *(none)* | 3 × `vec3` (`top_left`, `top_right`, `bottom_left` in mm) |
| `set_display_area` | `1440` (`0x05A0`) | 3 × `vec3` (`0x31F41`), `tag 0x10100`, `0x02 0x3039` | status (`FUN_1402c6f40`) |
| `get_geometry_mounting` | `1480` (`0x05C8`) | *(none)* | 2 × `vec3` (`lower`, `upper` mm) |
| `get_enabled_eye` | `1460` (`0x05B4`) | *(none)* | `u32` eye mask |
| `set_frequencies_output` | `1620` (`0x0654`) | `0x03` fixed32 Hz | status |
| `get_output_frequency` | `1610` (`0x064A`) | *(none)* | `f32` Hz |
| `enumerate_output_frequencies` | `1630` (`0x065E`) | *(none)* | `f32` array |
| `get_lowblinkmode` | `1920` (`0x0780`) | *(none)* | `u32` flag (`FUN_1402c6790`) |
| `set_lowblinkmode` | `1930` (`0x078A`) | `0x02` `0`/`1` | status (`FUN_1402c67b0`) |
| `power_save_activate` | `3000` (`0x0BB8`) | *(none)* | status (`FUN_1402c6c40`) |
| `power_save_deactivate` | `3010` (`0x0BC2`) | *(none)* | status (`FUN_1402c6c60`) |
| `pause_device` / `resume_device` | `3100` (`0x0C1C`) | `0x02` `1`=pause, `0`=resume | status (`FUN_1402c6d80`) |

---

## 7. Data Streams (`FUN_1402c4500`, `FUN_1402ce2a0`, `FUN_1402c2700`, `FUN_1402c1c30`)

Stream packets arrive with TTP `msg_type == 'S' (0x53)` and `opcode == stream_id`.
The payload starts with `[0x05, len=4, ((col_count + 1) << 16) | 0x0100]` (`FUN_1403af980`, `FUN_1402cf6a0`), followed by `col_count` column entries each prefixed by `[0x05, len=4, 0x00020BB9]` + `[0x02, len=4, col_id]` + value TLV.

### Key Stream IDs (`FUN_1402c4500`)
- **`0x0500` (1280) — Gaze / Combined Eye Stream** (subscribe index `1`, decoded in `FUN_1402ce2a0` -> `FUN_1402c1c30`):
  - Col `1` (`0x06` `u64`): Timestamp (microseconds)
  - Col `2` (`vec3` `0x31F41`): 3D gaze point (world mm)
  - Col `3` (`vec3` `0x31F41`): Left eye gaze origin (mm)
  - Col `4` (`vec3` `0x31F41`): Left eye gaze direction (unit vector)
  - Col `5` (`2× f32`): Left eye normalized 2D gaze point
  - Col `6` (`0x03` `f32`): Left pupil diameter (mm)
  - Col `7` (`0x02` `u32`): Left eye validity
  - Col `8` (`vec3` `0x31F41`): Left eye position in user/trackbox space
  - Col `9` (`vec3` `0x31F41`): Right eye gaze origin (mm)
  - Col `10` (`vec3` `0x31F41`): Right eye gaze direction (unit vector)
  - Col `11` (`2× f32`): Right eye normalized 2D gaze point
  - Col `12` (`0x03` `f32`): Right pupil diameter (mm)
  - Col `13` (`0x02` `u32`): Right eye validity
  - Col `0x1C` (`2× f32`): Combined normalized 2D gaze point `(x, y)` in `[0.0, 1.0]`
  - Col `0x1B` (`0x02` `u32`): Combined gaze validity
  - Col `0x22` (`vec3` `0x31F41`): Combined 3D gaze origin / head reference point
  - Col `0x24`, `0x25`, `0x27` (`vec3` `0x31F41`): Additional 3D eye/head vectors
- **`0x0504` (1284) — Presence Stream** (subscribe index `5`): Col `1` (`u64` ts), Col `2` (`u32` present).
- **`0x0505` (1285) — Extended / Wearable 3D Gaze & Head Stream** (subscribe index `6`, decoded in `FUN_1402c3400`): Col `1` (`u64` ts), Vec3s (`0x31F42` `fixed32`) at cols `2, 4, 8, 10, 0x12, 0x14`.
- **`0x0509` (1289) — Head / Pose Stream** (subscribe index `14`): Col `1` (`u64` ts), Col `2` (`u32` tracking status/validity), Cols `3..5` (`vec3` `0x31F42` position / rotation vectors), Col `6` (`fixed32` confidence/metric).
- **`0x1770` (6000) — User Presence** (subscribe index `8`, used by `platmod_stream_user_presence_subscribe`).
- **`0x1771` (6001) — IS5 Sync / IR Frame Metadata** (subscribe index `21`, `parse_is5_sync`): Used when host-side `inference_engine.dll` (OpenVINO) processes UVC/in-band IR frames.

---

## 8. Live Hardware Verification (`IS5_Large_Eyetracker_5`, FW `02a1a6a977`)
- **Verified live via USB/IP in WSL2 against `2104:0313` (`IS5FF-000000000001` placeholder serial):**
  - SCP properties: `/fw/fwversion=02a1a6a977`, `/fw/t2serverversion=02a1a6a977`, `/fw/upgradeprotocolversion=1`, `/hw/platformtype=IS5LEYETRACKER5`.
  - Negotiated TTP version: `0x10008`; PPU state: `0` (already unlocked).
  - Enumerated streams (`opcode 1200`): `0x0500` (44-column gaze/head-pose), `0x0501` & `0x050E` (280×280 8-bit 78,400-byte IR image streams), `0x0504` (notify), `0x0508`, `0x1770` (presence), `0x1771` (sync), `0x1772`, `0x1774`.
  - Live `0x0500` columns verified on valid tracking frames (`259/263` valid @ `33.1 Hz`):
    - `1` (`u64`): hardware microsecond timestamp
    - `2` / `8` (`Vec3`): left/right 3D eye origins in **UCS mm** (e.g. `z ≈ 603–605 mm`)
    - `3` / `9` (`Vec3`): left/right **TrackBox-normalized `[0..1]`** eye positions
    - `4` / `10` (`Vec3`): left/right 3D gaze point on screen (mm)
    - `5` / `11` (`Vec2` `0x00021F40`): left/right normalized 2D gaze point `[0..1]`
    - `6` / `12` (`Fixed32`): left/right **pupil diameter (mm)** (e.g. `4.4–4.6 mm`; `-1.0` when invalid)
    - `7` / `13` (`u32`): left/right eye validity (`0 = valid`, `4 = invalid`)
    - `20` (`u32`): frame counter; `27`/`28` & `31`/`32`: combined raw/filtered gaze validity + `Vec2 [0..1]`
    - `34` / `36` (`Vec3`): left/right 3D eye origins in **tracker-local mm** (e.g. `z ≈ 533–536 mm`)
    - `37`/`38` & `39`/`40` (`Vec3` + `u32` validity): left/right **TrackBox-normalized `[0..1]`** eye positions (NOT head position/Euler rotation!)
  - `opcode 1620` (`set_output_frequency`) returned status `0x20000500` for `133.0 Hz` on FW `02a1a6a977`; default on-chip `0x0500` stream runs at **~33.1 Hz**.
  - `tobii5d` derives 6DoF OpenTrack output from `HeadPose` (`0x0505`/`0x0509`) when present, otherwise computes true 3D `(x, y, z)` (cm), `roll`, and `yaw` directly from `left_eye_origin`/`right_eye_origin` (`col 2`/`8` UCS mm) blended with deadzone-scaled gaze (`col 32`/`28`) and smoothed via a Fang-verified One-Euro filter.

---

## 9. Display Setup & Eye Calibration ("Eye Sync") Protocol

Reverse-engineered via REA from `platform_runtime_IS5LEYETRACKER5_service.exe` (`FUN_1402b42c0`..`FUN_1402c6f40`) and `Tobii.Configuration.exe` (`EyeTrackerStaticSpecificationsProvider`, `MovingLinesScreenPlaneSetup`):

### Physical Geometry Constants (`Tobii.Configuration.exe`)
- **`IS5_Large_Eyetracker_5` 2-guide marker spacing:** `252.0 mm` (`NumberOfGuides = 2`).
- **Default mounting tilt:** `20.0°` relative to display plane.
- **Physical mounting offset vectors:** `(0, 0, -14.73)` mm (lower) and `(0, -13.42, 2.0)` mm (upper).
- **Moving-lines geometry formula** for normalized alignment lines `(left_norm, right_norm)`:
  - `width_mm = 252.0 / (right_norm - left_norm)`
  - `height_mm = width_mm * (aspect_h / aspect_w)`
  - `offset_x_mm = ((left_norm + right_norm) * 0.5 - 0.5) * width_mm`
- **`set_display_area` (`opcode 1440` / `0x05A0`, `FUN_1402c6f40`):** encodes `top_left`, `top_right`, `bottom_left` as `TAG_VEC3_F64` (`0x00031F41`) + 3 × `fixed64` (`Q22.42`, mm), followed by `tag 0x00010100` + `u32 0x00003039`.

### Calibration Sequence
1. **`calibration_start`** (`1010` / `0x03F2`, empty payload) — or **`calibration_start_per_eye`** (`1011` / `0x03F3`, `[u32 eye_mask]`).
2. **`calibration_clear`** (`1060` / `0x0424`, empty payload) to reset any previous buffered samples.
3. For each normalized stimulus point `(x, y)` in `[0.0, 1.0]`:
   - **`calibration_collect_data_2d`** (`1030` / `0x0406`, `[fixed64 x, fixed64 y, u32 3]`, 15s timeout), or
   - **`calibration_add_point_per_eye`** (`1032` / `0x0408`, `[fixed64 x, fixed64 y, u32 eye_mask]`, returns `[u32 calibrated_eyes_mask]`, 10s timeout).
   - Optionally remove a point via **`calibration_discard_data_2d`** (`1080` / `0x0438`, `[fixed64 x, fixed64 y, u32 3]`).
4. **`calibration_compute_and_apply`** (`1070` / `0x042E`, empty payload, 30s timeout) — or **`calibration_compute_and_apply_per_eye`** (`1071` / `0x042F`, returns `[u32 calibrated_eyes_mask]`).
5. **`calibration_stop`** (`1020` / `0x03FC`, empty payload) — always sent on exit/error so the device does not remain locked in `PLATMOD_ERROR_CALIBRATION_IN_PROGRESS`.
6. Optional persistence: **`calibration_retrieve`** (`1100` / `0x044C`) returns a raw `0x15` blob that can be saved to disk and restored later via **`calibration_apply`** (`1110` / `0x0456`, `[blob]`).
