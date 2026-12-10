# Fantech Phantom II VX6 — "Instant" chip protocol (`30fa:1040`)

Reverse-engineered from the vendor's *Phantom II VX6 Software V1.0* (`Gaming Mouse 3.0.exe`,
`HidD_SetFeature` / `HidD_GetFeature` call sites decompiled with Ghidra) and checked on a real
mouse (read-back, round-trip writes, restore from backup). The vendor installer itself is **not**
part of this repository (`*.exe` is git-ignored).

Legend: **[V]** verified on hardware by read-back · **[D]** decoded from the vendor code only
(not observable without seeing the LEDs / measuring motion) · **[?]** unknown.

## 1. HID layout

USB 1.1 **low-speed** device (1.5 Mbit/s), `bInterval = 10 ms` on both endpoints.

| Interface | hidraw | Reports |
|---|---|---|
| 0 | `hidraw5` | boot mouse: ID 1 input (5 buttons, X/Y 16-bit, wheel 8-bit) |
| 1 | `hidraw6` | ID 3 keyboard input · ID 2 consumer input · **ID 6** vendor input `0xFF00` (2 bytes, button/DPI events) · **ID 7 vendor Feature `0xFF01`, 7 data bytes** · ID 8 system control |

All configuration traffic is **Feature report ID 7, 8 bytes** on interface 1 (`hidraw6`):

```
byte:   0    1     2 .. 7
        07   op    d2 d3 d4 d5 d6 d7
```

`SetFeature` sends a command; `GetFeature` returns the answer **to the previous command** in
`byte[1]`. The MCU needs ~2–4 ms between the two (the vendor app sleeps 2–4 ms; without a pause
the reply lags by one command). [V]

## 2. Opcode `0x18` — onboard flash window [V]

Byte-addressed, 16-bit little-endian address. `n` is the window length (1..8; the app always uses 8).

| Action | Packet `d2 d3 d4 d5 d6 d7` | Notes |
|---|---|---|
| read byte `i` | `05 i lo hi 00 n-1` then `GetFeature` | answer in `byte[1]` = `mem[addr+i]` |
| end read | `00 00 lo hi 00 00` | |
| stage byte `i` | `03 i lo hi data n-1` | repeat for `i = 0..n-1` |
| **commit** | `09 00 lo hi 00 n-1` | after a ~4 ms pause — this *is* the persistence step |
| end write | `00 00 lo hi 00 00` | after a ~2 ms pause |

There is no separate "save to flash" command: a committed write is immediately persistent.
Reading the same offset with different `addr` just slides the window (`mem[addr..addr+8]`).

## 3. Profile area (`0x00..0x40`) [V = layout read-back; D = meaning]

Factory dump of the test unit:

```
00: 5a 03 a5 40 10 fa 30 10 | 21 22 23 24 25 2c 00 2b
10: 00 00 00 10 08 24 8c 01 | 1c 10 11 00 e3 ff 07 00
20: 00 1f ff ff 8f 00 0f f0 | 8f f0 0f b0 0f f0 f0 f7
30: 0f 0f ff 1f 00 00 00 00 | 00 00 05 00 00 00 8f 00
```

| Offset | Meaning | Encoding |
|---|---|---|
| `00` | valid flag | `0x5A` |
| `01` | profile index | bits 5-6 = active of the 4 profiles (Office / Game I / II / III) |
| `02` | valid flag | `0xA5` |
| `03..06` | identity | `PID` LE (`40 10`), `VID` LE (`fa 30`) |
| `08..0F`, `10` | **button function codes** (9 slots) | `0x21` Left · `0x22` Right · `0x23` Middle · `0x24` Back · `0x25` Forward · `0x00` none · other values kept verbatim (`0x2c`, `0x2b` = DPI / fire functions, [?]) |
| `13` | DPI code bit 4 | bit *i* = bit 4 of stage *i*'s code |
| `15..17` | **DPI codes**, 2 stages per byte | high nibble = even stage, low nibble = odd stage (6 stages) |
| `18` | **active DPI stage** | `0x18 \| stage` |
| `19` | **stage enable mask** | bit *i* = stage *i* enabled (6 bits) |
| `1A..1B` | rapid-fire ("Fire" key) interval | LE16 × 8 ms |
| `1C` | **LED mode + speed** | `1 mmm e sss`: `mmm` mode, `e` extension bit, `sss` speed (0-7) |
| `1D` | LED colour set | bit 7 = user-colour flag, bits 0-6 = which of the 7 palette colours take part in the cycle |
| `1E` | **polling-rate code** | `0`=125 Hz · `1`=250 · `3`=500 · `7`=1000 Hz (see §6) |
| `20..31` | DPI indicator colours | 4-bit R,G,B per stage (low nibbles; high nibbles = a second set) |
| `3A` | LED flags | `(user-colour<<7) \| (symmetry<<6) \| (colour-set<<4) \| 5` |
| `3F` | **LED brightness** | bits 4-6; the vendor UI draws `(7 − v)/7`, i.e. **0 = brightest, 7 = dimmest** |
| `44..` | extended function tables | second/third copies of the button table (not edited by `mousectl`) |

### 3a. DPI (a)

* Sensor codes `1..=24`, **code `0x0b` does not exist**. The vendor UI slider runs `0 … 7200`
  over 24 codes ⇒ **300 DPI per code** (`300 … 7200`). This scale is *derived from the UI*, not
  measured with a ruler test [D]. Retail pages quote 400–7200 DPI.
* Up to **6 stages** with an enable mask and an active stage (stage colours in §3, live op `0x14`).
* Test unit: codes `[2, 4, 8, 12, 16, 1]`, only stage 5 enabled, stage 5 active.

### 3b. Polling rate (b)

Codes `0 / 1 / 3 / 7` = 125 / 250 / 500 / 1000 Hz (decoded from the app's `USB_SPEED` mapping:
`3→0, 2→1, 1→3, else→7`). The stock app **always rewrites `7`** (`DAT_0066889a = 7`) so the
setting is effectively unused by the vendor tool, and the device enumerates as USB 1.1
low-speed with a 10 ms endpoint interval, so the host cannot poll faster than ~100 Hz anyway.
`mousectl` stores the code but this is **not observable** [D].

### 3c. LED (c)

* Modes are *effects*, not free RGB. The vendor list (`skins/1_INI_EN/LanguageText.ini`,
  `[UniqueName_LED]`, type = list position − 1) is: 0 DPI breath, 1 Cycle breath, 2 Constantly,
  3 Flowing water, 4 Single water, 5 Comet tail, 6 Neon, 7 Ambilight, 8 Flicker, 9 Star Trek,
  10 Water, 11 Enraptured, 12 Button Response, **13 Mute**. Entries 15/16 (single-colour breathing /
  cycle colour) are not written by the profile writer. [D]
* Encoding (vendor profile writer, `FUN_00419e50`): byte `1C` = `1 mmm e sss` as above.
  Types `0..=11`: `mmm` = type & 7, `e` = 0, and **bit 3 of the type is bit 7 of byte `0x33`**
  (types 8-11 Flicker…Enraptured). Type 12 (button response): `mmm=1, e=1`. Factory unit: type 6
  (**Neon**), speed 3.
* **Off = type 13 "Mute" [V]**: the app writes `e = 0` and **`sss = 7`** and leaves the effect bits
  (`mmm`, `0x33` bit 7) untouched. The normal speed slider is `0..=6`, so `sss = 7` is a reserved value
  that the firmware treats as "LEDs off". Verified on hardware: `1C = 0xE7` (neon bits, speed 7)
  turns the LED off and the mouse keeps working; writing a normal type + speed back restores the effect.
  Lowering brightness (field `3F`) does **not** turn the LED off.
* Colour: a 7-entry palette selected by the mask at `1D` (all 7 on in the factory state). No
  free 24-bit colour exists in this protocol; only the 4-bit DPI indicator colours are RGB.
* Live push (RAM only, sent by the vendor app on connect): opcode `0x13`
  `d2 = 0x80|mask · d3 = byte 1C · d4 = byte 3A · d5 = brightness field · d6 = (byte 33 bit 7) | fire/8 high · d7 = fire/8 low`
  (`d6` bit 7 carries bit 3 of the LED type, from `FUN_0047ecd0`).
  `mousectl` sends it best-effort after an LED write; flash stays the source of truth.

### 3d. Buttons, debounce, LOD (d)

* Remapping: function codes above. Slot order = Left, Right, Middle, Back, Forward (matches the
  vendor's KEYMAP table); slots 6-9 hold DPI/fire/LED-switch functions that `mousectl` keeps verbatim.
  `mousectl` stores plain mouse buttons / disabled / raw codes and refuses to leave no Left Click.
* **Debounce and LOD are not part of this protocol** (no field, UI control or opcode in the
  vendor software). The only timing value is the rapid-fire interval at `1A..1B`.
* Macros live in a larger area (`0x68+` … up to `0xF1F`) and are not handled.

## 4. Other opcodes seen in the vendor code (not needed by `mousectl`)

| Op | Packet | Use [D] |
|---|---|---|
| `0x0B` | `d2..d3` = X, `d4..d5` = Y (big-endian, signed) | macro "move cursor" step |
| `0x10` | `d2` = slot/1, `d3` = value | macro / fire state per button |
| `0x11` | `d2` = 0 / 2 | LED reaction press/release trigger |
| `0x13` | LED configuration, see §3c | live LED registers |
| `0x14` | `d2 = stage*0x20 \| G`, `d3 = R<<4 \| B` (4-bit) | live DPI indicator colour |
| `0x15` | 6 bytes | macro key state |
| `0x16` | `d3` = bit mask (F1/F2/F3 flags) | special keys |
| `0x17` | BE16 | unknown |
| `0x20` | zeros | released on app exit |
| `0x09`, `0x0A`, `0x12`, `0x61` | — | present in the binary but **never referenced** (dead code) |

Input report **ID 6** (`[06, code, flags]`) [D]: `code 1` / `2` increment / decrement an app-side
counter (the vendor UI's DPI + / −), `code 3` = profile switch (answer: `GetFeature` byte 6
bits 2-3 = new profile index), `code ≥ 0xF1` = physical button events routed through the button
table, `flags & 0x80` = release.

## 5. Persistence (e)

Writing through opcode `0x18` is persistent on commit (`09`). `mousectl`:

1. reads the 64-byte profile area **twice** and refuses to continue unless both dumps are equal;
2. saves `~/.config/mousectl/vx6-backup-initial.bin` (first run only) and `vx6-backup-last.bin`;
3. writes only the 8-byte chunks that changed, then reads everything back;
4. on mismatch rolls the touched chunks back to the previous contents.

To restore a backup, use the GUI (**Memory / Profiles** tab: restore the initial / last backup, or export / import a `.bin`) — the driver validates the dump (size, `5A/A5` header, VID:PID), commits it chunk by chunk, verifies by read-back and refreshes the live LED packet. By hand, write the 8-byte chunks back with the sequence of §2.
`vx6-backup-initial.bin` may hold more than the 64-byte profile area (the first backup dumps a larger window); only the first 64 bytes are written back.

## 6. What is **not** verified

* Visual LED behaviour of the effects and of brightness (only "Off" = Mute was confirmed by eye) —
  there is no read-back of the live LED state.
* The 300 DPI/code scale (derived from the vendor slider range).
* Whether the MCU applies a flash change immediately or on the next DPI-button press / replug:
  no GetFeature field reflects the live state (the default reply is constant).
* Polling-rate codes' effect (see §3b).
