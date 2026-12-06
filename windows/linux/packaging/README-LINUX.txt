Conduit for Linux
=================

Install for your user (no root needed):

    ./install.sh             # app menu entry + `conduit` launcher in ~/.local/bin
    ./install.sh --uninstall

Or run it in place: ./conduit

Conduit needs these programs from your distribution:

    adb      Fedora: android-tools       Debian/Ubuntu: adb               Arch: android-tools
    scrcpy   Fedora: scrcpy (COPR/RPM Fusion)   Debian/Ubuntu: scrcpy     Arch: scrcpy

and a Secret Service keyring for the pairing key (KWallet on KDE Plasma, GNOME Keyring on GNOME;
both are there by default). Conduit says so honestly when one is missing.

Wayland sessions: the workspace window is native Wayland. Mirroring windows (scrcpy), floating
alerts and the PC Mode taskbar run through XWayland, which lets Conduit place them and keep
Mirror Mode / PC Mode shortcuts working. Without XWayland those features fall back to what the
compositor allows.

Virtual machines (VMware, VirtualBox, QEMU, Parallels): Conduit detects the virtual GPU and draws
with Skia through XWayland, because the faster renderer shows a blank window there. Override with
CONDUIT_RENDERER=impeller or CONDUIT_RENDERER=skia.

Nothing leaves your computer except to your own paired phone: no accounts, no telemetry.
