# Performance of the Windows app

Measured on release builds from `scripts/build-windows.ps1`. One run each unless it says otherwise: these are first numbers, not
a statistic. Nothing with a phone is measured yet.

| What | 2027-01-02, Windows 11 x64, 16 GB | How |
|---|---|---|
| Start until the window is there | 715 ms (457 ms in a run of the build before A6) | process start to a main window |
| Idle, no phone, window open: memory | 219 MB working set, 243 MB private | 15 s after start |
| Idle, no phone, window open: CPU | 0.3 % of one core | over 15 s |
| Remote PC picture, 1600 pixels | 30 ms, 117 KB | `remote_pc` test, `--release --ignored` |
| Installed size | 74 MB | the release folder |
| Zip | 30 MB | |

Still to measure: idle with a phone, start and CPU of the mirror, Remote PC over Wi-Fi, the installer's size.
