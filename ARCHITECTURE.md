# Architecture

One library (`src/lib.rs`) is shared by the command line (`src/main.rs`) and the GTK window (`src/gui.rs`).

| Module | Job |
|---|---|
| `keyboard`, `protocol` | Effects stored in the keyboard, over the vendor interface |
| `lighting` | Live control of single lamps, over the standard LampArray interface |
| `system` | Power mode and fan speeds |
| `signals` | Waits for Ctrl+C and similar, so lighting can be handed back first |
| `lamps` (command line only) | The `legionctl lamps` commands |

## Lighting

    engine      plays a pattern on a worker thread, for the keyboard, a window, or both
    effects     the patterns, as functions of time
    layout      where lamps are: reported coordinates and observed positions
    lamparray   enumeration, control, colour updates, update pacing
    protocol    encodes and decodes the six reports
    hid         hidraw access and descriptor parsing

- **Two backends.** Firmware effects keep running with no program open. LampArray gives full control but needs a running program. They use separate USB interfaces, but LampArray colours only show after `Keyboard::set_live` allows them on the vendor interface.
- **Field positions come from the descriptor,** not from constants.
- **`FeatureIo` is the only way to the device,** so tests can replace it.
- **`LampArray` owns control.** Updates fail unless `take_control` was called, and dropping it hands control back.
- **Updates reuse one buffer.** `tests/no_alloc.rs` checks that frames do not allocate.
- **Calls block** for the USB transfer and the update interval. A window must use them from a worker thread, never the GTK thread.

## The window

`src/gui.rs` holds the window and the page for stored effects and power. `src/studio.rs` holds the Live patterns page. It sends choices to `Engine` and draws the frames that come back, so it never waits for the keyboard. The engine draws 30 frames a second, and stops when nothing is showing them.

Live patterns need the window open. Closing it, or ending it with a signal, hands the lighting back. After a suspend the engine opens the keyboard again; this has not been tested.

## Sources and licences

The project is GPL-2.0-or-later. `protocol.rs` adapts OpenRGB code under that licence. `lighting/` was written from the USB HID Usage Tables; OpenRGB's LampArray code is GPL-2.0-only and must not be copied here.
