import SwiftUI

/// What every Conduit window's SwiftUI tree shares: the live palette, the ambient background, the
/// look (solid or glass), the motion conditions of its own window, and the chosen light / dark scheme.
struct PixelWindowRoot: ViewModifier {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.colorScheme) private var systemColorScheme
    /// Follows this window only: a hidden window pauses its own animations.
    @ObservedObject var display: DisplayRefreshObserver
    @ObservedObject var art: NowPlayingArtStore
    @ObservedObject private var look = LookStore.shared
    @ObservedObject private var fonts = InterfaceFontStore.shared

    init(display: DisplayRefreshObserver, art: NowPlayingArtStore) {
        self.display = display
        self.art = art
    }

    func body(content: Content) -> some View {
        let solid = env.theme.palette(forSystemColorScheme: systemColorScheme)
        let ambient = art.ambient
        let palette = ambient == nil ? solid : solid.overAmbient
        let glass = look.glass(for: solid, isOverPicture: ambient != nil)
        ZStack {
            if let glass {
                GlassWindowBackground(glass: glass).ignoresSafeArea()
            } else {
                solid.surface.ignoresSafeArea()
            }
            AmbientBackground(image: solid.isDark ? ambient?.ambientDark : ambient?.ambientLight)
                .ignoresSafeArea()
                .accessibilityHidden(true)
            content
        }
        .background(glass == nil ? solid.surface : .clear)
        .environment(\.pixelPalette, (glass?.page ?? palette).typeface(fonts.choice))
        .environment(\.pixelSolidPalette, (glass?.floating ?? solid).typeface(fonts.choice))
        .environment(\.pixelGlass, glass)
        .environment(\.pixelMotion, PixelMotionContext(
            isWindowVisible: display.isWindowVisible,
            reduceMotion: display.reduceMotion
        ))
        // Monet seed swatches and "Dynamic from Now Playing" hue shifts cross-fade every surface.
        // Not the Glass slider: a spring on each of its steps would trail behind the pointer.
        .animation(PixelMotion.defaultEffects, value: palette)
        .preferredColorScheme(env.theme.preferredColorScheme)
        .onAppear {
            PixelFonts.registerIfNeeded()
            env.theme.applyWindowAppearances()
            PixelKeyboardModality.shared.installIfNeeded()
        }
    }
}
