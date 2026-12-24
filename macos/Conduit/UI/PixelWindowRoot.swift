import SwiftUI

/// What every Conduit window's SwiftUI tree shares: the live palette, the
/// motion conditions of its own window, and the chosen light / dark scheme.
struct PixelWindowRoot: ViewModifier {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.colorScheme) private var systemColorScheme
    /// Follows this window only: a hidden window pauses its own animations.
    @ObservedObject var display: DisplayRefreshObserver

    func body(content: Content) -> some View {
        let palette = env.theme.palette(forSystemColorScheme: systemColorScheme)
        ZStack {
            palette.surface.ignoresSafeArea()
            content
        }
        .background(palette.surface)
        .environment(\.pixelPalette, palette)
        .environment(\.pixelMotion, PixelMotionContext(
            isWindowVisible: display.isWindowVisible,
            reduceMotion: display.reduceMotion
        ))
        // Monet seed swatches and "Dynamic from Now Playing" hue shifts cross-fade every surface.
        .animation(PixelMotion.defaultEffects, value: palette)
        .preferredColorScheme(env.theme.preferredColorScheme)
        .onChange(of: env.theme.dynamicSource) { source in
            if source == .nowPlaying {
                env.theme.updateFromMedia(isPlaying: env.telemetry.isPlaying, artworkJpeg: env.telemetry.media?.artworkJpeg)
            }
        }
        .onAppear {
            PixelFonts.registerIfNeeded()
            env.theme.applyWindowAppearances()
            PixelKeyboardModality.shared.installIfNeeded()
        }
    }
}
