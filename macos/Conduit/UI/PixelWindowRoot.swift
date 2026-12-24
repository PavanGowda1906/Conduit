import SwiftUI

/// What every Conduit window's SwiftUI tree shares: the live palette, the ambient background, the
/// motion conditions of its own window, and the chosen light / dark scheme.
struct PixelWindowRoot: ViewModifier {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.colorScheme) private var systemColorScheme
    /// Follows this window only: a hidden window pauses its own animations.
    @ObservedObject var display: DisplayRefreshObserver
    @ObservedObject var art: NowPlayingArtStore

    func body(content: Content) -> some View {
        let solid = env.theme.palette(forSystemColorScheme: systemColorScheme)
        let ambient = art.ambient
        let palette = ambient == nil ? solid : solid.overAmbient
        ZStack {
            solid.surface.ignoresSafeArea()
            AmbientBackground(image: solid.isDark ? ambient?.ambientDark : ambient?.ambientLight)
                .ignoresSafeArea()
                .accessibilityHidden(true)
            content
        }
        .background(solid.surface)
        .environment(\.pixelPalette, palette)
        .environment(\.pixelSolidPalette, solid)
        .environment(\.pixelMotion, PixelMotionContext(
            isWindowVisible: display.isWindowVisible,
            reduceMotion: display.reduceMotion
        ))
        // Monet seed swatches and "Dynamic from Now Playing" hue shifts cross-fade every surface.
        .animation(PixelMotion.defaultEffects, value: palette)
        .preferredColorScheme(env.theme.preferredColorScheme)
        .onAppear {
            PixelFonts.registerIfNeeded()
            env.theme.applyWindowAppearances()
            PixelKeyboardModality.shared.installIfNeeded()
        }
    }
}
