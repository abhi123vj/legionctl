# legionctl

Keyboard lighting and power modes for the Lenovo Legion 5 15IAX10 (keyboard controller `048d:c195`) on Linux.

    cargo build --release
    sudo ./target/release/legionctl status
    sudo ./target/release/legionctl color ff8800
    sudo ./target/release/legionctl effect wave 2 red blue
    sudo ./target/release/legionctl brightness 5
    ./target/release/legionctl power performance

Lighting commands need `sudo` unless `70-legionctl.rules` is copied to `/etc/udev/rules.d/`.
That rule gives every program you run access to the keyboard's lighting device, which can also carry some key events.

Lighting changes replace the active keyboard profile, and the keyboard remembers them.

The lighting protocol comes from [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB), so this project is GPL-2.0-or-later.
