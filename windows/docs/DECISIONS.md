# Decisions on gated features

What was decided, why, and what would change it. Newest last.

| Date | Feature | Decision | Why |
|---|---|---|---|
| 2027-01-02 | W-P3-16 GPU path for Remote PC | not built | The protocol carries JPEG pictures, 15 a second at most. Plain capture takes 30 ms a picture (1600 pixels, this PC), so it keeps up. Video would need a new protocol in the shared core and the phone's app. |
| 2027-01-02 | Sound for Remote PC | not built | The protocol has no sound. The switch is hidden (`remotePcAudioAvailable`). |
| 2027-01-02 | W-P3-05, W-P2-06 native mirror (Media Foundation), D13 | not tried | scrcpy covers it. It needs a texture in the runner and a phone to measure against. `nativeMirrorAvailable` stays false. |
| 2027-01-02 | W-P3-06 phone as webcam | not tried | Needs Windows 11 and a registered media source that other programs load: a signed installer comes first. `virtualCameraSupported` stays false. |
| 2027-01-02 | W-P3-11 recording and snapshots of this PC | not built | No contract member, no page for it. Windows has both (Win+Shift+S, Win+Alt+R). |
| 2027-01-02 | W-P3-18 walk-away lock | not built | The risk is locking a PC whose user sits there. That has to be measured with a phone first. `proximityLockState` stays unavailable. |
| 2027-01-02 | W-P3-03 phone drive (Cloud Files) | not tried | Three days of its own, and it needs a phone. `cloudFilesAvailable` stays false. |
| 2027-01-02 | W-P3-07 controller | not built | The bundled scrcpy can forward one itself (`--gamepad=uhid`), which is the way to go; Game Mode, where it belongs, is not built. |
| 2027-01-02 | W-P3-19 MSIX, W-P3-02 Share sheet | not tried | Needs a signing certificate. The Share sheet needs the package, so it stays unavailable. |
| 2027-01-02 | W-P3-10 thumbnail buttons | cut | The jump list, the tray menu and a hotkey start the mirror already. |
| 2027-01-02 | W-P3-04 separate DPAPI store | not built | The only secrets are the pairings, which Credential Manager encrypts for this user already. |
| 2027-01-02 | Windows files on the GitHub release | open | Every push to `main` publishes. Adding Windows there means releasing to users: for the maintainers to decide. |
