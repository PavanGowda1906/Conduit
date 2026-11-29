# macOS Swift 6 Rules

- Target unsigned local builds (`CODE_SIGNING_ALLOWED=NO`) with `LSUIElement = true` and `SDL_MAC_BACKGROUND_APP=1` for `scrcpy 5.0.1` so no Dock `exec` icon appears.
- Never run blocking `Process` or file/ADB I/O on the main thread; isolate `@MainActor` / `ObservableObject` state per feature so rapid clicks never drop.
- Use at most one window-level `NSVisualEffectView` blur; avoid nested `.glassEffect` or `.hoverGlass` `.scaleEffect` jitter on inner controls.
- Use non-activating `NSPanel` floating toasts rather than `UNUserNotificationCenter` banners for live phone alerts.
