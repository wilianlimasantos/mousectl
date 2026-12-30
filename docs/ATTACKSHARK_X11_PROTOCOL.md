# Attack Shark X11: protocol notes

Sources: static analysis of the vendor's Windows application (`AttackShark.exe` and
`hiddriver_4.dll`, decompiled with Ghidra; the DLL only passes reports through) and the printed
manual. The X11 is screen `MS_4` of the application, which also serves other models: a control or
field existing in the program does not mean the X11 uses it.

Verified on a mouse **over the 2.4 GHz dongle** (written and read back): DPI of the active stage,
angle snap, ripple control (`04`), lighting mode, debounce (`05`), polling rate (`06`) and the button
map (`08`). **Nothing has been written over the cable.** Sleep timers, speed, brightness, colour,
macros (`09`) and `0C` have not been written to a mouse.

Legend: **[D]** read from the decompiled code or manual, **[?]** inferred, needs confirmation.

## Connections

| Mode | ID | Transport | mousectl |
|---|---|---|---|
| USB cable | `1d57:fa55` [D] | HID feature reports | implemented |
| 2.4 GHz | `1d57:fa60` [D], receiver shared with other models | HID feature reports | implemented |
| Bluetooth | `045e:0055` [?], names "X11 mouse 1/2" [D] | GATT `0xFEE3` write, `0xFEE4` notify [D] | not implemented |

Configuration uses the HID collection Usage Page `0x000B`, Usage 0; events use Usage Page
`0x000A` [D]. Input events carry the model id `0x55` [D].

## Reports

| Id | Direction | Length | Use |
|---|---|---|---|
| `A0` | set, get | 8 | read request and its status |
| `04` | get, set | 56 | DPI stages and sensor switches |
| `05` | get, set | 15 | lighting and power |
| `06` | get, set | 9 | polling rate |
| `08` | set, get | 59 | button map |
| `09` | set | 131, sent as 3 × 64 | macro |
| `0A` | get | 128 | snapshot of `06`, `04`, `05` and `08` |
| `0B` | get | 8 | firmware version |
| `0C` | set | 10 | sent before a full rewrite |
| `03` | input | 5 | events (below) |

The descriptor also declares `07`, `10` and `22`; the X11 screen never uses them. Other screens of the
application read `08` (X3) and `0C` (others), which is how reading `08` on the X11 was found.

## Framing

Byte 0 is the report id, byte 1 the report length, byte 2 is `01`. Checksums are the 16-bit
big-endian sum of the payload starting at byte 3. [D]

### Reading [D]

1. SetFeature (8 bytes) `A0 <id> <len> 00 <flag> 00 00 00`; flag is 0 for reports `0B` and `0C`,
   else 1.
2. GetFeature `A0` until byte 1 is `01`.
3. GetFeature `<id>` with `<len>` bytes.

The mouse's HID descriptor (interface 2) declares these feature reports, sizes including the id:
`04` 56, `05` 15, `06` 9, `07` 8, `08` 59, `09` 64, `0A` 8, `0B` 8, `0C` 10, `10` 8, `22` 64,
`A0` 8. `0A` is declared as 8 bytes but answers 128 after an `A0` request (below). A plain
GetFeature of `07`, `0A`, `10` or `22`, without a request, returns the same filler for all four.

Report `0B` returns `0B 08 01 12 00 00 00 00` on the tested mouse; `0112` (bytes 2..3) is the
firmware version **[?]**. `0C` reads `0C 0A 01 FE 05 FA 00 00 00 00`; the application discards it.

When the version's high byte is not `55` (as on the tested mouse) the vendor app reads `0A`
instead of `04`/`05`/`06`. Over the dongle mousectl does the same when loading, and falls back to
the individual reports if `0A` fails or does not check out; after a write, and over the cable, it
always reads them one by one. There is no known model query, so the model behind the shared dongle id
is not confirmed.

## `0A`: snapshot (128 bytes), read over the dongle

| Bytes | Content |
|---|---|
| 0..2 | `0A 80 01` |
| 3..4 | bytes 3..4 of `06` |
| 5..51 | bytes 3..49 of `04` |
| 52 | `00` |
| 53..54 | checksum of `04`, **little-endian** |
| 55..62 | bytes 3..10 of `05` |
| 63..64 | checksum of `05`, little-endian |
| 65..118 | bytes 3..56 of `08` |
| 119..120 | checksum of `08`, little-endian |
| 121..127 | `00` |

It holds nothing the individual reports do not: no battery or charging field.

## `04`: DPI (56 bytes) [D]

| Bytes | Content |
|---|---|
| 3 | angle snap (0/1, default 0) |
| 4 | ripple control (0/1, app default 1; the tested mouse had 0) |
| 5 | enabled-stage mask |
| 6, 7 | "high range" mask, written twice |
| 8..15 | sensor code per stage |
| 16..23 | x2 flag per stage |
| 24 | active stage, 1-based |
| 25..48 | 8 RGB stage colours |
| 49 | constant `02` on the X11; other screens write `01` or `03`, so it is not a setting **[?]** |
| 50..51 | checksum of bytes 3..49 |

DPI encoding: the sensor code of step `n` (1..=200) is the `n`-th positive integer that is not in
a short skip list (see `SKIPPED_CODES`).

| DPI | step `n` | x2 | high |
|---|---|---|---|
| 50..10000 (by 50) | DPI/50 | 0 | 0 |
| 10100..12000 (by 100) | DPI/100 | 1 | 0 |
| 12100..20000 (by 100) | DPI/100 | 0 | 1 |
| 20200..22000 (by 200) | DPI/200 | 1 | 1 |

The DPI that each code produces is **[?]**: it matches the manual's defaults
(800/1600/2400/3200/5000/22000) but was not measured.

## `05`: lighting and power (15 bytes) [D]

| Bytes | Content |
|---|---|
| 3 | mode << 4 |
| 4 | high nibble: deep sleep high nibble; low nibble: `9 - slider` (slider 4..8) |
| 5 | high nibble: deep sleep low nibble; low nibble: brightness 1..8 (modes 1 and 5, else 8) |
| 6..8 | RGB |
| 9 | "Sleep Time", 1..60 in units of 0.5 min |
| 10 | "Key Response Time" (debounce) / 2: 2..25 means 4..50 ms |
| 11..12 | checksum of bytes 3..10 |

Deep sleep is in minutes, 1..60. Modes: 0 off, 1 static, 2 breathing, 3 neon, 4 colour breathing,
5 static DPI, 6 breathing DPI (five more are hidden on the X11 screen).

## `06`: polling rate (9 bytes) [D]

`06 09 01 cc ~cc 00 00 00 00`, `cc` = `08`/`04`/`02`/`01` for 125/250/500/1000 Hz.

### Writing

SetFeature with the report. Over the dongle, wait for the input event `03 55 50 00 <id>` before
sending anything else, resending every 500 ms up to 10 times [D], observed for `06`. Over the
cable the vendor app just waits 200 ms [D].

## `08`: buttons (59 bytes), written and read back over the dongle

18 entries of `[type, p1, p2]` from byte 3, checksum of bytes 3..56 at 57..58. It **can be read** with
the usual `A0` request, although the X11 screen never does. mousectl reads it and keeps only macro
steps and repeat modes in `~/.config/mousectl/x11-buttons.toml`. The effect of a remap on the pointer
events has not been checked.

Factory mapping (from the app's default table), slots 1-based: 1 left, 2 right, 3 middle, 6 DPI
cycle, 7 forward, 8 back, 17 scroll up, 18 scroll down, all others off.

| Type | Action |
|---|---|
| `01` | off |
| `02` `03` `04` `05` `06` | left, right, middle, back, forward |
| `07` `08` | double click, fire |
| `09` `0A` `0B` `0C` | scroll up, scroll down, tilt left, tilt right |
| `0D` `0E` `0F` | DPI cycle, DPI up, DPI down |
| `10 00 03` | easy aim |
| `11 <mods> <key>` | keyboard shortcut (HID modifier byte and usage) |
| `12 00 <slot>` | macro stored in report `09`, slot = button slot |
| `29 00 03` | LED loop (hidden on the X11) |
| `15`..`1C` | media player, previous, next, play/pause, stop, mute, volume up, volume down |
| `1D` `1E` `20`..`26` | calculator, e-mail, browser forward/back/stop, my computer (`23`), refresh, home, search |

The "shortcut functions" menu (cut, copy, paste, new, open, save, find, redo, select all, print,
close window, swap windows, show desktop, run, lock PC, screen capture) and "browser favourites" are
plain `11` keyboard shortcuts, not firmware functions.

## `09`: macros (131 bytes) [D], implemented, **not yet written to a mouse**

| Bytes | Content |
|---|---|
| 2 | slot (button slot, 1..18) |
| 3 | repeat: 0 N times, 1 until any key is pressed (a toggle), 2 while held |
| 4..6 | copies of a record field the X11 screen leaves at 0 |
| 7 | N (times to play) |
| 28 | number of 2-byte pairs |
| 29.. | pairs |
| 129..130 | checksum of bytes 3..128 |

An event is `[delay/10 ms | 01 (press) or 81 (release), key]`, the delay being the pause after it
(the app always sets bit 0, and mousectl copies that). Keys are HID usages, modifiers `E0..E3`,
mouse buttons `F1..F5` (left, right, middle, back, forward). Above 1270 ms the event carries
`delay % 200` and is followed by `[delay / 200, 03]`. At most 46 events.

On the wire it is three 64-byte reports `09 40 <slot> <part> <60 bytes of bytes 3..130>`; over the
dongle the last one has length `0C`, and the acknowledge `03 55 50 00 09` comes after the third.

## Reset

There is no confirmed firmware reset. The "Reset" button of the X11 screen loads the application's own
defaults, then sends `0C 0A 01 FE 01 FE 00 00 00 00` and rewrites `04`, `05`, `06` and `08`. The same
`0C` precedes a profile switch. `mousectl reset --yes` does what the button does.

Application defaults: stages 800/1600/2400/3200/5000/22000, stage 2 active; angle snap off, ripple on;
lighting off, green; sleep 0.5 min, deep sleep 10 min, debounce 8 ms; 1000 Hz; factory buttons.

## In the program but not used by the X11

| Feature | Evidence |
|---|---|
| Lift-off distance 1/2 mm | checkbox `visible="false"`; `MS_4` never puts the value in a report (a 4K model does, in `04`) |
| Motion Sync | checkbox `visible="false"`; not sent by `MS_4` |
| Move Wake | checkbox `visible="false"`; not sent |
| Lighting modes 8..12 | list entries `visible="false"` |
| Tilt left/right, LED loop | menu entries `visible="false"` |
| DPI stages 7 and 8 | rows `visible="false"` in the X11 page; the report has room for 8 and mousectl offers them |
| Button types `13`, `14`, `2B`, `34`..`36`, `3C` | in the application's shared table, in no entry of the X11 menu |

## Input events

`03 55 <type> <p0> <p1>`:

| Type | Meaning |
|---|---|
| `10` | DPI stage changed, `p0` = stage 1..8 |
| `20` | polling rate changed |
| `40` | status: `p1` = battery %, `p0` = charge state |
| `50` | write acknowledge, `p0` = 0 is success, `p1` = report id |
| `60` | `p0` = 1..10, stored as the battery value without updating the screen **[?]** |
| `70` | lighting mode changed on the mouse, mode = `p0 >> 4` |
| `80` | `p0` = 1..5, only triggers saving the profile **[?]** |

There is no command to request the battery level: over the dongle the mouse sends `03 55 40 01
<percent>` every 2 to 4 seconds (verified), and `mousectl battery` just listens. Charging is `p0` = 3
over the dongle and `p0` != 2 over the cable [D], neither observed yet. Over the cable `p0` = 2 is
shown as 100% and `p1` is never used. No feature report carries the charging state.

## Bluetooth (not implemented)

GATT service `FEE3`, notifications on `FEE4`, carrying the same reports. Differences [D]: reading is
requested with `A1 08` (version), `A2 08` and `A0 08` (all settings in one notification); `A9`
notifications deliver numbered chunks **[?]**; report `06` is never sent, so there is no polling rate
setting. Waiting for a mouse paired in Bluetooth mode to probe.

## To confirm with the mouse

1. Cable: `mousectl info`, then one write at a time.
2. A macro in each repeat mode, and that a remapped button really sends the new action.
3. The two sleep timers, timed; speed, brightness and colour.
4. What `0C` does on its own.
5. HID report descriptors; VID/PID and GATT characteristics over Bluetooth.

The first value of each report that mousectl changes is saved to
`~/.config/mousectl/x11-report-XX-initial.bin`.
