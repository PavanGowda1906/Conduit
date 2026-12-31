import ConduitHelpers
import SwiftUI

/// Rows that stand together on the Alerts page: all of them, or those of one app.
struct AlertBlock: Identifiable {
    let id: String
    let items: [NotificationItem]

    static func blocks(_ items: [NotificationItem], byApp: Bool) -> [AlertBlock] {
        AlertsList.blocks(items, byApp: byApp, package: \.package).map { block in
            AlertBlock(id: byApp ? block.first?.package ?? "" : "all", items: block)
        }
    }
}

/// Search, app filter and the page's own menu, at the end of the Alerts header.
struct AlertsHeaderTools: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    @Binding var searchText: String
    @Binding var appFilter: String?
    @FocusState.Binding var searchFocused: Bool
    let apps: [AlertsList.App]

    var body: some View {
        HStack(spacing: 8) {
            if !apps.isEmpty || !searchText.isEmpty {
                filterMenu
                searchPill
            }
            pageMenu
        }
    }

    private var filterMenu: some View {
        Menu {
            choice("All apps", isOn: appFilter == nil) { appFilter = nil }
            if !apps.isEmpty { Divider() }
            ForEach(apps) { app in
                choice(app.name, isOn: appFilter == app.package) { appFilter = app.package }
            }
        } label: {
            HStack(spacing: 5) {
                PixelIcon("apps", size: 16)
                Text(AlertsList.short(apps.first { $0.package == appFilter }?.name ?? "All apps"))
                    .font(PixelTypography.labelMedium)
            }
            .foregroundStyle(palette.onSurface)
            .padding(.horizontal, 12)
            .frame(height: 36)
            .pixelSurface(palette.surfaceContainer, in: Capsule(), isControl: true)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .fixedSize()
        .help("Which app's alerts to show")
        .accessibilityLabel("Show alerts from")
    }

    @ViewBuilder
    private func choice(_ title: String, isOn: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            if isOn {
                Label(title, systemImage: "checkmark")
            } else {
                Text(title)
            }
        }
    }

    private var searchPill: some View {
        HStack(spacing: 8) {
            PixelIcon("search", size: 17)
                .foregroundStyle(palette.onSurfaceVariant)
            TextField("Search alerts…", text: $searchText)
                .textFieldStyle(.plain)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
                .focused($searchFocused)
            if !searchText.isEmpty {
                Button { searchText = "" } label: {
                    PixelIcon("close", size: 15)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(width: 28, height: 28)
                        .contentShape(Circle())
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                .help("Clear search")
                .accessibilityLabel("Clear search")
            }
        }
        .padding(.horizontal, 14)
        .frame(width: 220, height: 36)
        .pixelSurface(palette.surfaceContainerLow, in: Capsule())
    }

    private var pageMenu: some View {
        let store = env.notifications
        return Menu {
            Toggle("Floating alerts", isOn: Binding(get: { store.floatingAlertsEnabled }, set: { store.floatingAlertsEnabled = $0 }))
            // Banks, wallets, authenticators and password managers: their alerts show without the text.
            Toggle("Hide sensitive apps", isOn: Binding(get: { store.hideSensitiveApps }, set: { store.hideSensitiveApps = $0 }))
            Toggle("Group by app", isOn: Binding(get: { store.groupsByApp }, set: { store.groupsByApp = $0 }))
            if !store.muted.packages.isEmpty {
                Menu("Muted apps") {
                    ForEach(store.muted.packages, id: \.self) { package in
                        Button("Show floating alerts from \(name(of: package))") { store.setMuted(package, false) }
                    }
                }
            }
            Divider()
            Button("Show a test alert") { store.showTestAlert() }
            Button("Forget earlier alerts") { store.forgetEarlier() }
                .disabled(store.earlier.isEmpty)
        } label: {
            PixelIcon("more_vert", size: 18)
                .foregroundStyle(palette.onSurface)
                .frame(width: 36, height: 36)
                .pixelSurface(palette.surfaceContainer, in: Circle(), isControl: true)
                .contentShape(Circle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Floating alerts, sensitive apps, groups, muted apps")
        .accessibilityLabel("More for Alerts")
    }

    /// A muted app may have no alert just now.
    private func name(of package: String) -> String {
        if let shown = apps.first(where: { $0.package == package }) { return shown.name }
        let listed = env.appCatalog.apps.first { $0.package == package }?.label ?? ""
        return listed.isEmpty ? package : listed
    }
}

/// A part of the Alerts list that starts closed: title, count, arrow.
struct AlertFoldHeader: View {
    @Environment(\.pixelPalette) private var palette

    let title: String
    let count: Int
    let isOpen: Bool
    let toggle: () -> Void

    var body: some View {
        Button {
            withAnimation(PixelMotion.defaultSpatial) { toggle() }
        } label: {
            HStack(spacing: 8) {
                Text(title)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurfaceVariant)
                Text("\(count)")
                    .font(PixelTypography.numeric(12, weight: .semibold))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                    .background(palette.surfaceContainerHigh, in: Capsule())
                PixelIcon(isOpen ? "expand_less" : "expand_more", size: 18)
                    .foregroundStyle(palette.onSurfaceVariant)
                Spacer()
            }
            .contentShape(Rectangle())
            .padding(.leading, 4)
        }
        .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(8)))
    }
}

/// What a row's More button and its right-click menu offer about the alert's app.
struct AlertAppActions: View {
    @EnvironmentObject private var env: AppEnvironment
    let item: NotificationItem
    /// It is on the phone, not in Earlier.
    var isActive = true
    /// What clearing the app's alerts came to.
    var onCleared: (String?) -> Void = { _ in }

    /// Not for a test alert, which stands for no app.
    static func apply(to item: NotificationItem) -> Bool {
        !item.isTest && AndroidName.isValidPackage(item.package)
    }

    var body: some View {
        if Self.apply(to: item) {
            let isMuted = env.notifications.muted.contains(item.package)
            Button {
                env.notifications.setMuted(item.package, !isMuted)
            } label: {
                Label(isMuted ? "Show floating alerts from \(item.fields.appName)" : "No floating alerts from \(item.fields.appName)",
                      systemImage: isMuted ? "bell" : "bell.slash")
            }
            if isActive, env.notifications.isLive, env.notifications.clearable(of: item.package).count > 1 {
                Button {
                    Task { onCleared(await env.notifications.clear(package: item.package)) }
                } label: {
                    Label("Clear everything from \(item.fields.appName)", systemImage: "xmark.circle")
                }
            }
        }
    }
}
