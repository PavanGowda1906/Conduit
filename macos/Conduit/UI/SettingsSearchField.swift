import ConduitHelpers
import SwiftUI

/// The search in the Settings header (⌘F). A result jumps to its row.
struct SettingsSearchField: View {
    @Environment(\.pixelPalette) private var palette
    @Binding var query: String
    var focused: FocusState<Bool>.Binding
    let pick: (SettingsEntry) -> Void

    var body: some View {
        HStack(spacing: 10) {
            PixelIcon("search", size: 18)
                .foregroundStyle(palette.onSurfaceVariant)
            TextField("Search settings…", text: $query)
                .textFieldStyle(.plain)
                .focused(focused)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
                .onSubmit { if let first = SettingsSearch.results(query).first { pick(first) } }
                .onExitCommand { query = "" }
            if !query.isEmpty {
                Button { query = "" } label: {
                    PixelIcon("close", size: 16)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(width: 28, height: 28)
                        .contentShape(Circle())
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                .help("Clear search")
                .accessibilityLabel("Clear search")
            }
        }
        .padding(.horizontal, 16)
        .frame(width: 260, height: 38)
        .pixelSurface(palette.surfaceContainerHigh, in: Capsule())
    }
}

struct SettingsSearchResults: View {
    @Environment(\.pixelPalette) private var palette
    let query: String
    let pick: (SettingsEntry) -> Void

    var body: some View {
        let found = SettingsSearch.results(query)
        PixelSegmentedGroup {
            if found.isEmpty {
                PixelGroupRow(position: .single) {
                    Text("No setting matches \u{201C}\(query)\u{201D}")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }
            ForEach(Array(found.enumerated()), id: \.element.title) { index, entry in
                Button { pick(entry) } label: {
                    PixelGroupRow(position: .position(index: index, count: found.count), useHighestOnHover: true,
                                  padding: EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 16)) {
                        HStack(spacing: 14) {
                            PixelIcon(entry.group.icon, size: 18)
                                .foregroundStyle(palette.onSurfaceVariant)
                            Text(entry.title)
                                .font(PixelTypography.labelLarge)
                                .foregroundStyle(palette.onSurface)
                            Spacer()
                            Text(entry.group.title)
                                .font(PixelTypography.labelMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                    }
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(12)))
            }
        }
    }
}

// MARK: - Rows the search can find

private struct SettingsFoundKey: EnvironmentKey {
    static let defaultValue: String? = nil
}

extension EnvironmentValues {
    /// The row the search just jumped to (`SettingsEntry.id`).
    var settingsFound: String? {
        get { self[SettingsFoundKey.self] }
        set { self[SettingsFoundKey.self] = newValue }
    }
}

private struct SettingsRowMark: ViewModifier {
    @Environment(\.settingsFound) private var found
    @Environment(\.pixelPalette) private var palette
    let id: String

    func body(content: Content) -> some View {
        content
            .overlay {
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(palette.primary, lineWidth: 2)
                    .opacity(found == id ? 1 : 0)
                    .allowsHitTesting(false)
            }
            .animation(PixelMotion.defaultEffects, value: found == id)
            .id(id)
    }
}

extension View {
    /// `title`: as in `SettingsSearch.entries`.
    func settingsRow(_ title: String) -> some View { modifier(SettingsRowMark(id: SettingsSearch.anchor(title))) }
}
