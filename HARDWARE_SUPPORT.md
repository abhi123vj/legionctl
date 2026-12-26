# Hardware support

Tested on one machine: Lenovo Legion 5 15IAX10 (83F0), BIOS S2CN26WW, Ubuntu 26.04, kernel 7.0.0-56.

Status words: **simulated** means unit tested against a fake device. **Hardware tested** means seen working on the machine above.

| Feature | Status |
|---|---|
| LampArray enumeration (24 lamps) | Hardware tested |
| Lamp updates, single and batched | Hardware tested: 24 of 24 zones confirmed by colour read-back |
| Handing lighting back to the firmware | Hardware tested |
| Physical zone positions | Confirmed by eye: 24 full-height strips, left to right |
| Forced kill during a test | Hardware tested: lamps stay as they were until `lamps restore` |
| Firmware effects, colour, brightness | Implemented; reading is hardware tested |
| Power modes, fan speeds | Implemented; reading is hardware tested |
| Individual keys | Not supported: the controller exposes 24 zones |

## Keyboard controller

ITE 8258, USB `048d:c195`, with two HID interfaces:

| Interface | Usage page | Used for |
|---|---|---|
| 0 | 0xFF89 (vendor) | Stored firmware effects and brightness (`src/protocol.rs`) |
| 1 | 0x59 (Lighting And Illumination) | Live LampArray control (`src/lighting/`) |

`/dev/hidrawN` numbers change between boots, so both are found by their descriptors.

## LampArray interface

Source: [USB HID Usage Tables 1.6](https://usb.org/sites/default/files/hut1_6.pdf), section 26. The captured report descriptor is `tests/lamparray_descriptor.bin`. All reports are feature reports; lengths include the ID byte.

| ID | Bytes | Report | Direction |
|---|---|---|---|
| 1 | 23 | Array attributes | read |
| 2 | 3 | Choose which lamp report 3 describes | write |
| 3 | 29 | Lamp attributes | read |
| 4 | 51 | Update up to 8 lamps | write |
| 5 | 10 | Set a range of lamps to one colour | write |
| 6 | 2 | AutonomousMode: 1 firmware, 0 host | write |

The keyboard reports:

- 24 lamps, each with 255 levels of red, green and blue.
- An intensity level count of 1, so intensity can only be 0 or 1. The specification lets a device ignore a whole report that goes above it.
- A minimum of 2.4 ms between updates and a 4 ms update latency.
- No key bindings.

A full frame takes 3 reports. Only the last one sets `LampUpdateComplete`, so the frame appears at once.

## The live switch

LampArray reports alone are not enough. The keyboard accepts them without error and keeps running its stored profile until a vendor command on interface 0 allows them:

| Bytes (padded to 960) | Effect |
|---|---|
| `07 AA C0 03 00` | Show LampArray colours |
| `07 AA C0 03 01` | Run the stored profile again |

This command is **not officially documented**. It was found by a [Lenovo Legion Toolkit contributor](https://github.com/LenovoLegionToolkit-Team/LenovoLegionToolkit/pull/556) on a Legion Pro 7 16IAX10H. On the 15IAX10, identical updates were ignored before it and shown after it, and the stored profile was the same afterwards.

## Reading colours back

A plain read of feature report 7 on interface 0, with no command first, returns operation 0x03 and a colour for each LED 1 to 24. Lamp N is LED N + 1. Colours are after brightness: at 5/9, 255 reads as 141.

## Speed

Measured with `lamp_bench`, release build, 6 seconds per row:

| Target | Achieved | Median frame | Slowest | CPU of one core |
|---|---|---|---|---|
| 30 fps | 30.0 | 2.70 ms | 5.40 ms | 0.38% |
| 60 fps | 60.0 | 2.58 ms | 3.20 ms | 0.71% |
| No limit | 223.5 | 4.45 ms | 6.52 ms | 1.37% |

These are transfer times. How fast the LEDs visibly change was not measured.

## Zone positions

The zones are 24 full-height strips. Lamp 0 is at the left edge and lamp 23 at the right. The keyboard reports the same thing: one row, with X rising from 9.0 to 324.4 mm.

This was confirmed by eye with lamps 0-5, 6-11, 12-17 and 18-23 in four colours, which showed as side-by-side blocks. The order inside each block comes from the reported X values. OpenRGB's 4 x 6 grid does not match this keyboard.

Which keys each strip covers has not been recorded. To add that, or use another mapping:

    legionctl lamps test --save zones.txt
    legionctl lamps --layout zones.txt

## Returning lighting to the firmware

`LampArray::release` sends report 6 with `AutonomousMode = 1` (sections 26.6 and 26.10.1), then the live switch with value 1. Repeating it is safe. Lamp updates and this setting are not persistent (sections 26.10 and 26.11).

| How the program ends | What happens |
|---|---|
| Finishes, `q`, end of input, error, panic | The program sends the handback |
| Ctrl+C, Ctrl+Z, SIGTERM, SIGHUP, SIGQUIT | Caught, then the program sends the handback |
| SIGKILL, crash | **No handback.** The last colours stay. `legionctl lamps restore` brought the stored effect back |

If `restore` fails, shut down, unplug the charger for 10 seconds and start again. This has not been needed or tested. Shutting down alone may not be enough, because the controller can keep standby power.

## Taking control

The ITE 8258 can keep drawing its own effect while `AutonomousMode` is already 0. Writing 0 again then does nothing. `take_control` therefore sends the live switch, writes 1, then writes 0, after all lamp attributes have been read. This behaviour was described by [LOQ-24-zone-RGB-controller](https://github.com/JVN321/LOQ-24-zone-RGB-controller) (MIT); no code was copied.

The same project reports that malformed reports can put the controller into a recovery mode (`048d:89db`). Every report sent here has the exact length from the descriptor.

Reading reports 5 and 6 back fails with EPIPE on this keyboard, so the current mode cannot be queried directly.

## Known limits

- Reading a stored profile (interface 0, operation 0xCC) also makes it the active one. Only read the profile that is already active, as `Keyboard::groups` does.
- The LampArray standard has no colour read-back, so that uses the vendor interface.
- Suspend and resume have not been tested.
- Live colours need a running program. Only firmware effects last without one.
- Another program using LampArray at the same time would compete for the lamps.
- A [kernel LampArray driver](https://lwn.net/Articles/1092470/) has been proposed and could take over this interface in future.
