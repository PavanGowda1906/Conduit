# Conduit for Windows: release notes (draft)

Draft UI copy for the first Windows release, written by Track B for Manoj to finish in I2. Every line must still
be true on the build that ships: strike or reword anything the release candidate does not do.

## What it is

Conduit connects this PC to your Android phone over a USB cable or your own Wi-Fi, encrypted end to end. No
account, no cloud, no telemetry: nothing leaves your PC except to your paired phone.

## What you can do

- **Home:** the connection in plain words (USB or Wi-Fi, and why not when it is not), battery, network and
  storage, quick actions, the phone's Now Playing with controls, and Send to phone for text and links.
- **Alerts and calls:** your phone's notifications in Conduit and as small in-app pop-ups that never take focus.
  Windows notifications are not used for phone content, so nothing lands in the Action Center history. One-time
  codes can be copied without entering Windows clipboard history. Calls show Answer and Decline, never the caller.
  Focus Assist is respected: pop-ups show, wait, or skip, as you choose.
- **Files:** browse the phone's storage, search, upload, download, rename and delete (with confirmation), with a
  transfer list. Files from the phone get Windows-safe names and are only opened when they are a picture, video,
  sound, PDF, text or Office file without macros; anything else is shown in File Explorer instead.
- **Apps:** the phone's apps with icons; open, stop, details, uninstall and install an APK.
- **Mirror & Camera:** the phone screen in a window you can use with mouse and keyboard, the phone camera, recording
  to MP4, wireless mirroring, PC Mode with app windows, and Remote PC (the phone controls this PC; asks every time
  and shows a red bar while it runs).
- **Activity:** transfers, problems and recent actions in one place.
- **Settings:** phones (pairing by code, QR or a zero-click USB offer you confirm), connection, alerts, files,
  mirroring, keyboard shortcuts, Wallpaper & Style, About & Diagnostics.
- **Two looks:** Pixel or Liquid Glass (Clear to Tinted), light or dark, five colour presets and the bundled
  terminal themes. High Contrast or Windows transparency effects off always shows the plain look.
- **Keyboard:** Ctrl+1..6 for sections, Ctrl+, for Settings, Ctrl+K to search everything, Tab to every control.
- **First run:** a short setup that explains privacy, the phone app, USB debugging and pairing. Every step can be
  skipped.

## Known limitations

- Windows 11 is the main target. Windows 10 22H2 works with fewer features; the app says which and why.
- x64 only. Windows on ARM is not supported in this release.
- The release is **unsigned** unless the release notes of the download say otherwise: Windows SmartScreen may warn
  the first time you run it.
- Not in this release (shown as "arrives later" in the app, never half working): Explorer "Send to phone", the
  Windows Share sheet, the phone as a drive in File Explorer, jump list tasks, the taskbar badge, Windows Hello lock,
  the virtual webcam, phone media in the Windows media controls, controller support. *(Manoj: update to the I2 state.)*
- The phone app must be installed and USB debugging allowed once; some phones need Restricted Settings allowed
  for notification access on Android 15 and 16.
- Other Windows users on the same PC share the local adb server; the connection to your phone is still encrypted
  and paired. *(Manoj: reword after SECURITY-WINDOWS 5.1/5.2.)*

## Where Conduit keeps data

- Settings: `%LOCALAPPDATA%\Conduit` *(Manoj: confirm after SECURITY-WINDOWS 3.2 moves them from Roaming)*.
- Pairing keys: Windows Credential Manager (or DPAPI), on this PC only.
- Recordings: `Videos\Conduit`. Files you download go where you choose.
- No logs contain notification text, clipboard contents, file contents or keys.

## Uninstall

Settings > Apps > Installed apps > Conduit > Uninstall, or delete the portable folder. To also remove your data,
choose "Remove my data" in the uninstaller *(Manoj: only if 8.5 ships)*, or delete `%LOCALAPPDATA%\Conduit` and
the Conduit entries in Credential Manager.
