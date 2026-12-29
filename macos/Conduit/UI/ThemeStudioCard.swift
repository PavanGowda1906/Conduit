import AppKit
import ConduitHelpers
import SwiftUI

/// Settings › Look: dynamic color source (Off / Wallpaper / Phone / Now Playing),
/// the static or fallback theme (Material You seeds, ~800 bundled terminal themes, user theme
/// files), the accent hue for terminal themes, Light / Dark / System appearance, and the look
/// (Pixel, or Liquid Glass with its tint).
struct ThemeStudioCard: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    enum ThemeTab: Hashable {
        case material, terminal, mine
    }

    @State private var tab: ThemeTab = .material
    @State private var didPickInitialTab = false
    @State private var importError: String?
    @ObservedObject private var look = LookStore.shared

    private var theme: PixelThemeStore { env.theme }

    var body: some View {
        PixelCard(radius: 28, padding: 22, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 22) {
                header
                dynamicSection
                themeSection
                if theme.staticTheme.isTerminalStyle, let selected = theme.selectedTerminalTheme {
                    accentSection(selected)
                }
                appearanceSection
                lookSection
            }
        }
        .onAppear {
            guard !didPickInitialTab else { return }
            didPickInitialTab = true
            switch theme.staticTheme {
            case .monet: tab = .material
            case .terminal: tab = .terminal
            case .custom: tab = .mine
            }
        }
    }

    // MARK: Header

    private var header: some View {
        HStack(spacing: 12) {
            ZStack {
                Circle()
                    .fill(palette.surfaceContainerLow)
                    .frame(width: 44, height: 44)
                PixelIcon("palette", size: 22, isFilled: true)
                    .foregroundStyle(palette.accent)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text("Wallpaper and style")
                    .font(PixelTypography.titleLarge)
                    .foregroundStyle(palette.onSurface)
                Text("Colors from your wallpaper, your phone or a theme")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            Spacer()
            HStack(spacing: 6) {
                Circle()
                    .fill(palette.accent)
                    .frame(width: 8, height: 8)
                Text("Accent \(palette.seedHex)")
                    .font(PixelTypography.numeric(11, weight: .semibold))
                    .foregroundStyle(palette.primary)
                    .contentTransition(.interpolate)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(palette.surfaceContainerLow, in: Capsule())
        }
    }

    // MARK: Dynamic color

    private var dynamicSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionLabel("Colors from")
            PixelSegmentedButtons(
                DynamicThemeSource.allCases.map { PixelSegment($0, $0.displayName) },
                selection: Binding(
                    get: { theme.dynamicSource },
                    set: { source in
                        withAnimation(PixelMotion.defaultEffects) { theme.dynamicSource = source }
                    }
                ),
                trackColor: palette.surfaceContainerLow
            )
            .frame(maxWidth: 520)

            HStack(spacing: 8) {
                PixelIcon(theme.dynamicSource.icon, size: 16, isFilled: theme.isDynamicActive)
                    .foregroundStyle(theme.isDynamicActive ? palette.primary : palette.onSurfaceVariant)
                Text(theme.dynamicStatusLine)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if theme.dynamicSource == .wallpaper {
                    PixelPillButton("Re-read", icon: "refresh", role: .surface, height: 30) {
                        theme.wallpaper.refresh(force: true)
                    }
                    .help("Read the current desktop picture again")
                }
            }
            .animation(PixelMotion.defaultEffects, value: theme.dynamicStatusLine)
        }
    }

    // MARK: Static / fallback theme

    private var themeSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline) {
                sectionLabel(theme.dynamicSource == .off ? "Theme" : "Theme while there are none")
                Spacer()
                Text(theme.staticThemeDisplayName)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.primary)
                    .lineLimit(1)
            }
            if theme.dynamicSource != .off {
                Text("Shown whenever \(theme.dynamicSource.displayName.lowercased()) colors aren't available.")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
            }

            PixelSegmentedButtons(
                [
                    PixelSegment(ThemeTab.material, "Material You"),
                    PixelSegment(ThemeTab.terminal, "Terminal themes"),
                    PixelSegment(ThemeTab.mine, "My themes"),
                ],
                selection: $tab,
                trackColor: palette.surfaceContainerLow
            )
            .frame(maxWidth: 520)

            Group {
                switch tab {
                case .material:
                    HStack(spacing: 14) {
                        ForEach(MonetSeedPreset.allCases) { preset in
                            monetSwatchButton(preset)
                        }
                    }
                case .terminal:
                    TerminalThemeBrowser()
                case .mine:
                    UserThemesPanel(importError: $importError)
                }
            }
            .transition(.opacity)
            .animation(PixelMotion.defaultEffects, value: tab)
        }
    }

    @ViewBuilder
    private func monetSwatchButton(_ preset: MonetSeedPreset) -> some View {
        let selected = theme.staticTheme == .monet(preset)
        let colors = preset.swatchColors

        Button {
            withAnimation(PixelMotion.defaultEffects) {
                theme.staticTheme = .monet(preset)
            }
        } label: {
            VStack(spacing: 6) {
                ZStack {
                    Circle()
                        .fill(palette.surfaceContainerLow)
                        .frame(width: 52, height: 52)
                    VStack(spacing: 0) {
                        HStack(spacing: 0) { colors.0; colors.1 }
                        HStack(spacing: 0) { colors.2; colors.3 }
                    }
                    .frame(width: 44, height: 44)
                    .clipShape(Circle())

                    if selected {
                        Circle()
                            .fill(palette.surfaceContainerHighest)
                            .frame(width: 22, height: 22)
                            .overlay {
                                PixelIcon("check", size: 14, weight: .bold)
                                    .foregroundStyle(palette.primary)
                            }
                            .transition(.scale(scale: 0.3).combined(with: .opacity))
                    }
                }
                Text(preset.displayName)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(selected ? palette.primary : palette.onSurfaceVariant)
                    .lineLimit(1)
            }
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94, haptic: true, focusShape: .rounded(16)))
        .animation(PixelMotion.fastSpatial, value: selected)
    }

    // MARK: Accent

    private func accentSection(_ terminal: TerminalTheme) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionLabel("Accent")
            PixelGlideScope("theme.accent") {
                HStack(spacing: 8) {
                    ForEach(ThemeAccent.allCases, id: \.self) { choice in
                        AccentChip(
                            title: choice.displayName,
                            color: Color(ThemeRoleMapper.resolvedAccent(for: terminal, choice: choice)),
                            isSelected: theme.accent == choice
                        ) {
                            withAnimation(PixelMotion.defaultEffects) { theme.accent = choice }
                        }
                    }
                }
            }
            Text("The color of buttons and switches, out of the theme's own. Auto prefers blue.")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    // MARK: Appearance

    private var appearanceSection: some View {
        let forced = theme.forcedIsDark
        return VStack(alignment: .leading, spacing: 10) {
            sectionLabel("Light or dark")
            PixelSegmentedButtons(
                AppearancePreference.allCases.map { PixelSegment($0, $0.displayName) },
                selection: Binding(
                    get: { theme.appearance },
                    set: { mode in
                        withAnimation(PixelMotion.defaultEffects) { theme.appearance = mode }
                    }
                ),
                trackColor: palette.surfaceContainerLow
            )
            .frame(maxWidth: 320)
            .disabled(forced != nil)
            .opacity(forced != nil ? 0.5 : 1)

            // Always one line: the page must not move when the colours change with the music.
            Text(forced.map { "\(theme.staticThemeDisplayName) has a \($0 ? "dark" : "light") background, so it sets the appearance." }
                 ?? "System goes with this Mac's appearance.")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    // MARK: Look

    private var lookSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionLabel("Surfaces")
            PixelSegmentedButtons(
                AppLook.allCases.map { PixelSegment($0, $0.title) },
                selection: $look.look,
                trackColor: palette.surfaceContainerLow
            )
            .frame(maxWidth: 320)

            if look.look == .glass {
                if look.reduceTransparency {
                    Text("Reduce Transparency is on in System Settings, so the Pixel look shows.")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                } else {
                    glassSlider.transition(.opacity)
                }
            }
        }
    }

    private var glassSlider: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Glass")
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurface)
            PixelSlider("Glass", value: $look.glassTint, in: 0...1)
                .accessibilityElement()
                .accessibilityLabel("Glass")
                .accessibilityValue("\(Int((look.glassTint * 100).rounded())) percent tinted")
                .accessibilityAdjustableAction { direction in
                    let step = direction == .increment ? 0.05 : -0.05
                    look.glassTint = GlassTint.saved(look.glassTint + step)
                }
            HStack {
                Text("Clear")
                Spacer()
                Text("Tinted")
            }
            .font(PixelTypography.labelSmall)
            .foregroundStyle(palette.onSurfaceVariant)
        }
        .frame(maxWidth: 320)
    }

    private func sectionLabel(_ text: String) -> some View {
        Text(text)
            .font(PixelTypography.labelMedium)
            .foregroundStyle(palette.onSurfaceVariant)
    }
}

// MARK: - Terminal theme browser

private struct TerminalThemeBrowser: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    enum Brightness: Hashable {
        case all, dark, light
    }

    @State private var search = ""
    /// `search` once typing pauses (Task 12): 819 themes are filtered once, not per keystroke.
    @State private var appliedSearch = ""
    @State private var searchDebounce: Task<Void, Never>?
    @State private var filterCache = Memoized<ThemeFilterKey, [TerminalTheme]>()
    @State private var brightness: Brightness = .all
    /// The theme that was chosen when the list appeared: it stands first, so the list needs no
    /// scrolling to show it (`scrollTo` also moved the whole Settings page).
    @State private var pinnedName: String?

    private struct ThemeFilterKey: Equatable {
        let catalogVersion: Int
        let brightness: Brightness
        let query: String
    }

    private var catalog: TerminalThemeCatalog { env.theme.catalog }

    private var selectedName: String? {
        if case .terminal(let name) = env.theme.staticTheme { return name }
        return nil
    }

    private var filtered: [TerminalTheme] {
        let catalog = self.catalog
        let brightness = self.brightness
        let q = appliedSearch.trimmingCharacters(in: .whitespaces).lowercased()
        let key = ThemeFilterKey(catalogVersion: catalog.version, brightness: brightness, query: q)
        return filterCache.value(for: key) {
            catalog.themes.filter { t in
                switch brightness {
                case .all: break
                case .dark: if !t.isDark { return false }
                case .light: if t.isDark { return false }
                }
                return q.isEmpty || t.name.lowercased().contains(q)
            }
        }
    }

    private func firstShown(_ themes: [TerminalTheme]) -> [TerminalTheme] {
        guard let pinnedName, let i = themes.firstIndex(where: { $0.name == pinnedName }), i > 0 else { return themes }
        var out = themes
        out.insert(out.remove(at: i), at: 0)
        return out
    }

    private func searchChanged(_ text: String) {
        searchDebounce?.cancel()
        let delay = SearchDebounce.delay(for: text)
        guard delay > .zero else {
            appliedSearch = text
            return
        }
        searchDebounce = Task { @MainActor in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            appliedSearch = text
        }
    }

    var body: some View {
        let themes = firstShown(filtered)
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                HStack(spacing: 8) {
                    PixelIcon("search", size: 17)
                        .foregroundStyle(palette.onSurfaceVariant)
                    TextField("Search \(catalog.themes.count) themes (Catppuccin, Gruvbox, Nord…)", text: $search)
                        .textFieldStyle(.plain)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurface)
                        .onChange(of: search) { searchChanged($0) }
                    if !search.isEmpty {
                        Button { search = "" } label: {
                            PixelIcon("close", size: 15).foregroundStyle(palette.onSurfaceVariant)
                                .frame(width: 28, height: 28)
                                .contentShape(Circle())
                        }
                        .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                        .accessibilityLabel("Clear search")
                    }
                }
                .padding(.horizontal, 14)
                .frame(height: 38)
                .background(palette.surfaceContainerLow, in: Capsule())

                PixelGlideScope("theme.brightness") {
                    HStack(spacing: 6) {
                        PixelFilterChip("All", isSelected: brightness == .all) { brightness = .all }
                        PixelFilterChip("Dark", icon: "dark_mode", isSelected: brightness == .dark) { brightness = .dark }
                        PixelFilterChip("Light", icon: "light_mode", isSelected: brightness == .light) { brightness = .light }
                    }
                }
            }

            if !catalog.isLoaded {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading themes…")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .frame(maxWidth: .infinity, minHeight: 120)
            } else if themes.isEmpty {
                Text("No themes match “\(search)”.")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .frame(maxWidth: .infinity, minHeight: 120)
            } else {
                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(themes, id: \.name) { t in
                            ThemeListRow(
                                theme: t,
                                caption: nil,
                                isSelected: selectedName == t.name
                            ) {
                                withAnimation(PixelMotion.defaultEffects) {
                                    env.theme.staticTheme = .terminal(t.name)
                                }
                            }
                        }
                    }
                    .padding(6)
                }
                .frame(height: 320)
                .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            }

            Text("Themes from Ghostty (iTerm2-Color-Schemes, MIT). Each one sets light or dark itself.")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
        }
        .onAppear {
            pinnedName = selectedName
            catalog.loadIfNeeded()
        }
    }
}

// MARK: - User themes

private struct UserThemesPanel: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @Binding var importError: String?

    private var library: UserThemeLibrary { env.theme.library }

    private var selectedPath: String? {
        if case .custom(let path) = env.theme.staticTheme { return path }
        return nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                PixelPillButton("Import a theme…", icon: "upload_file", role: .primary, height: 36) {
                    importTheme()
                }
                PixelPillButton("Open themes folder", icon: "folder_open", role: .tonal, height: 36) {
                    library.revealThemesFolder()
                }
                PixelPillButton("Reload", icon: "refresh", role: .surface, height: 36) {
                    library.rescan()
                }
                Spacer()
            }

            if let importError {
                HStack(spacing: 8) {
                    PixelIcon("error", size: 16, isFilled: true)
                    Text(importError)
                        .font(PixelTypography.bodyMedium)
                    Spacer()
                    Button { self.importError = nil } label: { PixelIcon("close", size: 15).frame(width: 28, height: 28).contentShape(Circle()) }
                        .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                        .accessibilityLabel("Dismiss")
                }
                .foregroundStyle(palette.onErrorContainer)
                .padding(12)
                .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            }

            if library.entries.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("No theme files yet")
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text("Import a file or drop one into \(Self.tildePath(UserThemeLibrary.themesFolder)). Run pywal and its colors appear here automatically.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            } else {
                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(library.entries) { entry in
                            if let t = entry.theme {
                                ThemeListRow(
                                    theme: t,
                                    caption: caption(for: entry),
                                    isSelected: selectedPath == entry.id,
                                    isLive: entry.isLive
                                ) {
                                    withAnimation(PixelMotion.defaultEffects) {
                                        env.theme.staticTheme = .custom(entry.id)
                                    }
                                }
                                .help(entry.id)
                            } else {
                                brokenRow(entry)
                            }
                        }
                    }
                    .padding(6)
                }
                .frame(maxHeight: 280)
                .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            }

            Text("Reads Ghostty, kitty, Alacritty (TOML/YAML), pywal colors.json, base16/base24 YAML, Xresources, iTerm2 .itermcolors and Windows Terminal JSON. Files in \(Self.tildePath(UserThemeLibrary.themesFolder)), \(Self.tildePath(UserThemeLibrary.ghosttyThemesFolder)) and the pywal cache re-apply live when they change.")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func caption(for entry: UserThemeEntry) -> String {
        [entry.format?.rawValue, entry.sourceLabel].compactMap { $0 }.joined(separator: " · ")
    }

    private func brokenRow(_ entry: UserThemeEntry) -> some View {
        HStack(spacing: 12) {
            PixelIcon("warning", size: 18, isFilled: true)
                .foregroundStyle(palette.error)
                .frame(width: 44)
            VStack(alignment: .leading, spacing: 2) {
                Text(entry.fileName)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                Text(entry.error ?? "Couldn't read this file")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.error)
            }
            Spacer()
        }
        .padding(8)
        .help(entry.id)
    }

    private func importTheme() {
        let panel = NSOpenPanel()
        panel.title = "Import Theme"
        panel.prompt = "Import"
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        // Theme files are often extensionless (Ghostty) or use many different extensions.
        panel.allowsOtherFileTypes = true
        let config = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".config")
        if FileManager.default.fileExists(atPath: config.path) { panel.directoryURL = config }
        Task {
            guard await Dialogs.choose(panel), let url = panel.url else { return }
            do {
                let id = try library.importTheme(from: url)
                importError = nil
                withAnimation(PixelMotion.defaultEffects) {
                    env.theme.staticTheme = .custom(id)
                }
            } catch {
                importError = "Couldn't import \(url.lastPathComponent): \(error.localizedDescription)"
            }
        }
    }

    static func tildePath(_ url: URL) -> String {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        return url.path.hasPrefix(home) ? "~" + url.path.dropFirst(home.count) : url.path
    }
}

// MARK: - Shared rows & chips

/// One theme in a list: a mini terminal preview, the name, the six ANSI hues, and a check when selected.
private struct ThemeListRow: View {
    @Environment(\.pixelPalette) private var palette
    @State private var hovering = false

    let theme: TerminalTheme
    let caption: String?
    let isSelected: Bool
    var isLive = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(Color(theme.background))
                    Text("Aa")
                        .font(PixelTypography.numeric(12, weight: .bold))
                        .foregroundStyle(Color(theme.foreground))
                }
                .frame(width: 44, height: 30)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(palette.outlineVariant.opacity(0.5), lineWidth: 1)
                )

                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 6) {
                        Text(theme.name)
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(isSelected ? palette.onSecondaryContainer : palette.onSurface)
                            .lineLimit(1)
                        if isLive {
                            Text("LIVE")
                                .font(PixelTypography.numeric(9, weight: .bold))
                                .foregroundStyle(palette.strong.text)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(palette.strong.color, in: Capsule())
                        }
                    }
                    if let caption {
                        Text(caption)
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(1)
                    }
                }

                Spacer(minLength: 8)

                HStack(spacing: 4) {
                    ForEach(1..<7, id: \.self) { i in
                        Circle()
                            .fill(Color(theme.ansi[i]))
                            .frame(width: 11, height: 11)
                    }
                }

                PixelIcon("check", size: 16, weight: .bold)
                    .foregroundStyle(palette.primary)
                    .opacity(isSelected ? 1 : 0)
                    .scaleEffect(isSelected || PixelMotion.reduceMotion ? 1 : 0.4)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background {
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(isSelected ? palette.secondaryContainer : palette.onSurface.opacity(hovering ? 0.06 : 0))
            }
            .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .animation(PixelMotion.fastEffects, value: hovering)
            .animation(PixelMotion.fastSpatial, value: isSelected)
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.98, focusShape: .rounded(14)))
        .onHover { hovering = $0 }
    }
}

/// Filter-chip-style accent choice with a dot in the hue it would apply.
private struct AccentChip: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelGlideGroup) private var glide
    @State private var hovering = false

    let title: String
    let color: Color
    let isSelected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Circle()
                    .fill(color)
                    .frame(width: 12, height: 12)
                    .overlay(Circle().strokeBorder(palette.outlineVariant, lineWidth: 1))
                Text(title)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(isSelected ? palette.strong.text : palette.onSurface)
            }
            .padding(.horizontal, 12)
            .frame(height: 34)
            .background {
                ZStack {
                    Capsule().fill(hovering ? palette.surfaceContainerHighest : palette.surfaceContainer)
                    if isSelected {
                        if let glide {
                            Capsule().fill(palette.strong.color)
                                .matchedGeometryEffect(id: glide.id, in: glide.namespace)
                        } else {
                            Capsule().fill(palette.strong.color)
                        }
                    }
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastSpatial, value: isSelected)
    }
}
