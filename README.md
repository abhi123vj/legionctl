# legionctl

Keyboard lighting and power modes for the Lenovo Legion 5 15IAX10 (keyboard controller `048d:c195`) on Linux.

    cargo build --release
    sudo ./target/release/legionctl status
    sudo ./target/release/legionctl color ff8800
    sudo ./target/release/legionctl effect wave 2 red blue
    sudo ./target/release/legionctl brightness 5
    ./target/release/legionctl power performance

There is also a window with live patterns and the same controls (needs the GTK 4 and libadwaita 1.7+ development packages):

    cargo build --release --features gui
    ./target/release/legionctl-gui

Run it as your normal user, with the udev rule below installed; without the rule only power mode and fans work.

Lighting commands need `sudo` unless `70-legionctl.rules` is copied to `/etc/udev/rules.d/`.
That rule gives every program you run access to the keyboard's lighting device, which can also carry some key events.

Lighting changes replace the active keyboard profile, and the keyboard remembers them.

The lighting protocol comes from [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB), so this project is GPL-2.0-or-later.
