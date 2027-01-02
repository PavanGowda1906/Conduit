import AppKit
import ConduitHelpers
import SwiftUI

/// The 48 pt PC Mode taskbar (Stitch dark monochrome): App Drawer button and Android nav pill on
/// the left; pinned and running apps, overflow menu, divider and tiling switcher in the centre; the
/// system tray zone on the right. Observes only `TaskbarModel`. Nothing clips: apps that do not
/// fit move into the overflow menu.
struct TaskbarView: View {
    @ObservedObject var model: TaskbarModel
    @Namespace private var focusNamespace
    /// Measured zone widths (initially the left zone's layout width).
    @State private var leftWidth: CGFloat = Metrics.leftZoneEstimate
    @State private var rightWidth: CGFloat = 0

    enum Metrics {
        static let button: CGFloat = 32
        static let appWidth: CGFloat = 36
        static let appHeight: CGFloat = 32
        static let appSpacing: CGFloat = PcModeStyle.spaceXS
        static let navButton: CGFloat = 28
        static let layoutButton = CGSize(width: 28, height: 24)
        static let zoneGap: CGFloat = PcModeStyle.spaceMD
        /// Overflow button plus its spacing.
        static let overflow: CGFloat = 32 + PcModeStyle.spaceSM
        /// Spacing + divider + spacing + tiling switcher (4 + 5 x 28 + 4 x 4 + 4).
        static let centerFixed: CGFloat = PcModeStyle.spaceSM + 1 + PcModeStyle.spaceSM
            + (2 * PcModeStyle.spaceXS + 5 * layoutButton.width + 4 * PcModeStyle.spaceXS)
        /// Drawer button + spacing + nav pill (4 + 3 x 28 + 4).
        static let leftZoneEstimate: CGFloat = button + PcModeStyle.spaceSM + (2 * PcModeStyle.spaceXS + 3 * navButton)
    }

    var body: some View {
        GeometryReader { proxy in
            let visible = visibleAppCount(totalWidth: proxy.size.width)
            HStack(spacing: 0) {
                leftZone
                    .taskbarAnchor(.leftZone)
                Spacer(minLength: Metrics.zoneGap)
                centerZone(visible: visible)
                Spacer(minLength: Metrics.zoneGap)
                TaskbarTrayZone(model: model.tray)
                    .taskbarAnchor(.rightZone)
            }
            .padding(.horizontal, PcModeStyle.spaceLG)
            .frame(width: proxy.size.width, height: proxy.size.height)
        }
        .frame(maxWidth: .infinity, minHeight: PcModeStyle.taskbarHeight, maxHeight: PcModeStyle.taskbarHeight)
        .background(PcModeStyle.surfaceTaskbar.opacity(0.97))
        .overlay(alignment: .top) {
            Rectangle().fill(PcModeStyle.outlineTaskbar).frame(height: 1)
        }
        .coordinateSpace(name: TaskbarAnchorKey.space)
        .onPreferenceChange(TaskbarAnchorKey.self) { anchors in
            model.anchors = anchors
            if let left = anchors[.leftZone]?.width, left != leftWidth { leftWidth = left }
            let right = anchors[.rightZone]?.width ?? 0
            if right != rightWidth { rightWidth = right }
        }
        .contextMenu {
            Button("Overview") { model.actions?.toggleOverview() }
            Button("Show desktop") { model.actions?.showDesktop() }
            Divider()
            Button("Keyboard shortcuts") { model.actions?.showShortcutList() }
        }
        .environment(\.colorScheme, .dark)
    }

    private func visibleAppCount(totalWidth: CGFloat) -> Int {
        let available = totalWidth - 2 * PcModeStyle.spaceLG - leftWidth - rightWidth - 2 * Metrics.zoneGap
            - Metrics.centerFixed - 4
        return TaskbarFit.visibleCount(count: model.items.count, available: available, itemWidth: Metrics.appWidth,
                                       spacing: Metrics.appSpacing, overflowWidth: Metrics.overflow)
    }

    // MARK: Left zone

    private var leftZone: some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            Button {
                model.actions?.toggleDrawer()
            } label: {
                PcModeDrawerGlyph()
                    .fill(model.isDrawerOpen ? PcModeStyle.onActive : PcModeStyle.onSurface)
                    .frame(width: 14, height: 14)
                    .frame(width: Metrics.button, height: Metrics.button)
            }
            .buttonStyle(PcModeFlatButtonStyle(resting: model.isDrawerOpen ? PcModeStyle.active : PcModeStyle.containerHigh,
                                               showsHover: !model.isDrawerOpen))
            .help(model.drawerHelp)
            .accessibilityLabel("All apps")
            .taskbarAnchor(.drawer)

            HStack(spacing: 0) {
                TaskbarNavButton(title: "Overview", isActive: model.isOverviewOpen) {
                    model.actions?.toggleOverview()
                } glyph: { color in
                    PcModeOverviewGlyph().stroke(color, lineWidth: 1.6)
                }
                .taskbarAnchor(.overview)
                TaskbarNavButton(title: "Home", isActive: false) {
                    model.actions?.showDesktop()
                } glyph: { color in
                    PcModeHomeGlyph().stroke(color, lineWidth: 1.6)
                }
                TaskbarNavButton(title: "Back", isActive: false) {
                    model.actions?.goBack()
                } glyph: { color in
                    PcModeBackGlyph().stroke(color, style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
                }
            }
            .padding(.horizontal, PcModeStyle.spaceXS)
            .frame(height: Metrics.button)
            .background(Capsule().fill(PcModeStyle.containerHigh))
        }
    }

    // MARK: Centre zone

    private func centerZone(visible: Int) -> some View {
        let shown = Array(model.items.prefix(visible))
        let overflow = Array(model.items.dropFirst(visible))
        let focusedPackage = model.items.first(where: { $0.item.isFocused })?.id
        return HStack(spacing: PcModeStyle.spaceSM) {
            if !shown.isEmpty {
                HStack(spacing: Metrics.appSpacing) {
                    ForEach(shown) { entry in
                        TaskbarAppButton(entry: entry, namespace: focusNamespace, pinnedFull: model.pinnedFull,
                                         isOnDesktop: model.onDesktop.map { $0.contains(entry.item.package) },
                                         actions: model.actions)
                    }
                }
                .animation(PixelMotion.defaultSpatial, value: focusedPackage)
            }
            if !overflow.isEmpty {
                overflowMenu(overflow)
            }
            Rectangle()
                .fill(PcModeStyle.outline)
                .frame(width: 1, height: 20)
            tilingSwitcher
        }
        .fixedSize()
    }

    private func overflowMenu(_ entries: [TaskbarAppEntry]) -> some View {
        Menu {
            ForEach(entries) { entry in
                Button(entry.item.isRunning ? "\(entry.label) ●" : entry.label) {
                    model.actions?.activate(entry.item)
                }
            }
        } label: {
            Text("…")
                .font(PcModeStyle.titleSm)
                .foregroundColor(PcModeStyle.onSurface)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .menuIndicator(.hidden)
        .fixedSize()
        .frame(width: Metrics.button, height: Metrics.button)
        .background(Capsule().fill(PcModeStyle.containerHigh))
        .help(entries.count == 1 ? "1 more app" : "\(entries.count) more apps")
        .accessibilityLabel("More apps")
    }

    private var tilingSwitcher: some View {
        HStack(spacing: PcModeStyle.spaceXS) {
            ForEach(TileLayout.allCases, id: \.self) { layout in
                let isActive = model.layout == layout
                Button {
                    model.actions?.selectLayout(layout)
                } label: {
                    PcModeLayoutGlyph(layout: layout)
                        .stroke(isActive ? PcModeStyle.onActive : PcModeStyle.onSurfaceVariant, lineWidth: 1.4)
                        .frame(width: 14, height: 12)
                        .frame(width: Metrics.layoutButton.width, height: Metrics.layoutButton.height)
                }
                .buttonStyle(PcModeFlatButtonStyle(resting: isActive ? PcModeStyle.active : .clear, showsHover: !isActive))
                .help(isActive ? "\(layout.title). Click again to let windows float" : layout.title)
                .accessibilityLabel(layout.title)
                .accessibilityAddTraits(isActive ? .isSelected : [])
            }
        }
        .padding(PcModeStyle.spaceXS)
        .frame(height: Metrics.button)
        .background(Capsule().fill(PcModeStyle.containerHigh))
        .animation(PixelMotion.defaultEffects, value: model.layout)
    }
}

// MARK: - Right zone

/// The system tray (Stitch right zone): notification bell with the unread badge, route + battery
/// pill, stacked clock and the Quick Settings button. Its width is measured, so the centre zone's
/// overflow fitting leaves room for it.
struct TaskbarTrayZone: View {
    @ObservedObject var model: TaskbarTrayModel

    var body: some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            if let isOn = model.gameMode { gameMode(isOn) }
            bell
                .taskbarAnchor(.notifications)
            if model.routeText != nil || model.batteryPercent != nil {
                statusPill
            }
            Button {
                model.actions?.toggleCalendar()
            } label: {
                TaskbarClock()
                    .frame(height: TaskbarView.Metrics.button)
            }
            .buttonStyle(PcModeFlatButtonStyle(resting: model.isCalendarOpen ? PcModeStyle.containerHigh : .clear,
                                               cornerRadius: PcModeStyle.radiusSM))
            .help("Calendar")
            .accessibilityHint("Shows the calendar")
            .accessibilityAddTraits(model.isCalendarOpen ? .isSelected : [])
            .taskbarAnchor(.clock)
            Button {
                model.actions?.toggleQuickSettings()
            } label: {
                PixelIcon("tune", size: 16)
                    .foregroundColor(model.isQuickSettingsOpen ? PcModeStyle.onActive : PcModeStyle.onSurface)
                    .frame(width: TaskbarView.Metrics.button, height: TaskbarView.Metrics.button)
            }
            .buttonStyle(PcModeFlatButtonStyle(resting: model.isQuickSettingsOpen ? PcModeStyle.active : PcModeStyle.containerHigh,
                                               showsHover: !model.isQuickSettingsOpen))
            .help("Quick settings")
            .accessibilityLabel("Quick settings")
            .accessibilityAddTraits(model.isQuickSettingsOpen ? .isSelected : [])
            .taskbarAnchor(.quickSettings)
        }
        .fixedSize()
        .animation(PixelMotion.defaultEffects, value: model.isQuickSettingsOpen)
        .animation(PixelMotion.defaultEffects, value: model.isNotificationsOpen)
    }

    private func gameMode(_ isOn: Bool) -> some View {
        Button {
            model.actions?.toggleGameMode()
        } label: {
            PixelIcon("sports_esports", size: 16, isFilled: isOn)
                .foregroundColor(isOn ? PcModeStyle.onActive : PcModeStyle.onSurface)
                .frame(width: TaskbarView.Metrics.button, height: TaskbarView.Metrics.button)
        }
        .buttonStyle(PcModeFlatButtonStyle(resting: isOn ? PcModeStyle.active : PcModeStyle.containerHigh, showsHover: !isOn))
        .help(isOn ? "End game mode" : "Start game mode")
        .accessibilityLabel("Game mode")
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private var bell: some View {
        let badge = PcModeTrayText.badge(model.unreadCount)
        return Button {
            model.actions?.toggleNotifications()
        } label: {
            PixelIcon("notifications", size: 16, isFilled: model.isNotificationsOpen)
                .foregroundColor(model.isNotificationsOpen ? PcModeStyle.onActive : PcModeStyle.onSurface)
                .frame(width: TaskbarView.Metrics.button, height: TaskbarView.Metrics.button)
        }
        .buttonStyle(PcModeFlatButtonStyle(resting: model.isNotificationsOpen ? PcModeStyle.active : PcModeStyle.containerHigh,
                                           showsHover: !model.isNotificationsOpen))
        .overlay(alignment: .topTrailing) {
            if let badge {
                Text(badge)
                    .font(PcModeStyle.labelSm.monospacedDigit())
                    .foregroundColor(PcModeStyle.onActive)
                    .padding(.horizontal, PcModeStyle.spaceXS)
                    .frame(minWidth: 16, minHeight: 16)
                    .background(Capsule().fill(PcModeStyle.active))
                    .offset(x: 2, y: -2)
                    .allowsHitTesting(false)
            }
        }
        .help(badge.map { "Notifications · \($0) unread" } ?? "Notifications")
        .accessibilityLabel(model.unreadCount == 1 ? "1 unread notification"
            : model.unreadCount > 0 ? "\(model.unreadCount) unread notifications" : "Notifications")
    }

    /// `Cable │ 82%`; parts that are unknown are left out.
    private var statusPill: some View {
        HStack(spacing: PcModeStyle.spaceMD) {
            if let route = model.routeText {
                HStack(spacing: PcModeStyle.spaceXS) {
                    PixelIcon(model.routeIcon ?? "link", size: 15, isFilled: true)
                        .foregroundColor(PcModeStyle.onSurface)
                    Text(route)
                        .font(PcModeStyle.monoSm)
                        .foregroundColor(PcModeStyle.onSurface)
                        .lineLimit(1)
                }
                .help(model.routeHelp ?? route)
            }
            if model.routeText != nil && model.batteryPercent != nil {
                Rectangle()
                    .fill(PcModeStyle.outline)
                    .frame(width: 1, height: 14)
            }
            if let level = model.batteryPercent {
                HStack(spacing: PcModeStyle.spaceXS) {
                    PixelIcon(PcModeTrayText.batteryIconName(percent: level, charging: model.batteryCharging), size: 15, isFilled: true)
                        .foregroundColor(PcModeStyle.onSurface)
                    Text("\(level)%")
                        .font(PcModeStyle.monoSm)
                        .foregroundColor(PcModeStyle.onSurface)
                }
                .help(model.batteryCharging ? "Phone battery \(level)%, charging" : "Phone battery \(level)%")
            }
        }
        .padding(.horizontal, PcModeStyle.spaceMD)
        .frame(height: TaskbarView.Metrics.button)
        .background(Capsule().fill(PcModeStyle.containerHigh))
        .accessibilityElement(children: .combine)
    }
}

/// Stitch's stacked clock: the time over `EEE, M/d`, refreshed every minute. The time follows the
/// Mac's 12/24-hour setting (formatted with the current locale each minute, so a change shows up
/// at the next tick).
private struct TaskbarClock: View {
    var body: some View {
        TimelineView(.everyMinute) { context in
            VStack(alignment: .trailing, spacing: 2) {
                Text(context.date.formatted(date: .omitted, time: .shortened))
                    .font(PcModeStyle.labelMd.monospacedDigit())
                    .foregroundColor(PcModeStyle.onSurface)
                Text(context.date.formatted(.dateTime.weekday(.abbreviated).month(.defaultDigits).day()))
                    .font(PcModeStyle.labelSm.monospacedDigit())
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
            }
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, PcModeStyle.spaceXS)
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: - Buttons

/// One glyph of the Overview / Home / Back pill. Glyphs brighten on hover; an open popover shows
/// as a white circle.
private struct TaskbarNavButton<Glyph: View>: View {
    let title: String
    let isActive: Bool
    let action: () -> Void
    let glyph: (Color) -> Glyph
    @State private var hovering = false

    init(title: String, isActive: Bool, action: @escaping () -> Void, @ViewBuilder glyph: @escaping (Color) -> Glyph) {
        self.title = title
        self.isActive = isActive
        self.action = action
        self.glyph = glyph
    }

    var body: some View {
        Button(action: action) {
            glyph(isActive ? PcModeStyle.onActive : (hovering ? PcModeStyle.onSurface : PcModeStyle.onSurfaceVariant))
                .frame(width: 12, height: 12)
                .frame(width: TaskbarView.Metrics.navButton, height: TaskbarView.Metrics.navButton)
        }
        .buttonStyle(PcModeFlatButtonStyle(resting: isActive ? PcModeStyle.active : .clear, showsHover: !isActive))
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(title)
        .accessibilityLabel(title)
    }
}

/// A pinned or running app. Click focuses (or opens a pinned app), minimizes the focused window, or lists
/// several windows; ⌥-click closes its top window, right-click offers window actions. The focused app gets the single focus pill, which glides
/// between buttons with matchedGeometryEffect.
private struct TaskbarAppButton: View {
    let entry: TaskbarAppEntry
    let namespace: Namespace.ID
    let pinnedFull: Bool
    /// nil: the desktop has no icons.
    let isOnDesktop: Bool?
    weak var actions: TaskbarActions?

    var body: some View {
        Button {
            if NSEvent.modifierFlags.contains(.option) {
                actions?.closeTopWindow(of: entry.item)
            } else {
                actions?.click(entry.item)
            }
        } label: {
            ZStack(alignment: .bottom) {
                TaskbarAppIcon(icon: entry.icon, size: 22)
                    .frame(width: TaskbarView.Metrics.appWidth, height: TaskbarView.Metrics.appHeight)
                    .opacity(entry.item.isMinimized ? 0.45 : 1)
                if entry.item.isRunning {
                    Circle()
                        .fill(entry.item.isFocused ? PcModeStyle.active : PcModeStyle.onSurfaceVariant)
                        .frame(width: 4, height: 4)
                        .padding(.bottom, 2)
                }
            }
            .frame(width: TaskbarView.Metrics.appWidth, height: TaskbarView.Metrics.appHeight)
            .background {
                if entry.item.isFocused {
                    Capsule()
                        .fill(PcModeStyle.containerHigh)
                        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
                        .matchedGeometryEffect(id: "pcmode.taskbar.focus", in: namespace)
                }
            }
        }
        .buttonStyle(PcModeFlatButtonStyle(showsHover: !entry.item.isFocused))
        .help(help)
        .accessibilityLabel(accessibilityText)
        .contextMenu { menu }
    }

    private var help: String {
        if entry.item.taskIds.count > 1 { return "\(entry.label) (\(entry.item.taskIds.count) windows)" }
        if entry.item.isMinimized { return "\(entry.label), minimized, click to restore" }
        return entry.item.isFocused ? "\(entry.label), click to minimize" : entry.label
    }

    private var accessibilityText: String {
        if entry.item.isFocused { return "\(entry.label), focused" }
        if entry.item.isMinimized { return "\(entry.label), minimized" }
        return entry.item.isRunning ? "\(entry.label), running" : entry.label
    }

    /// Window controls that never depend on the phone's own caption bar.
    @ViewBuilder private var menu: some View {
        let running = entry.item.isRunning
        Button(entry.item.isMinimized ? "Restore" : "Focus") { actions?.activate(entry.item) }
            .disabled(!running)
        Button("Minimize") { actions?.toggleMinimize(entry.item) }
            .disabled(!running || entry.item.isMinimized)
        Button(entry.isMaximized ? "Restore size" : "Maximize") { actions?.toggleMaximize(entry.item) }
            .disabled(!running)
        Divider()
        Button("Left half") { actions?.snap(.left, item: entry.item) }
            .disabled(!running)
        Button("Right half") { actions?.snap(.right, item: entry.item) }
            .disabled(!running)
        Button("Only this window") { actions?.monocle(entry.item) }
            .disabled(!running)
        Divider()
        if entry.item.isPinned {
            Button("Unpin") { actions?.togglePin(entry.item.package) }
        } else if pinnedFull {
            Button("Pinned apps full") {}
                .disabled(true)
        } else {
            Button("Pin") { actions?.togglePin(entry.item.package) }
        }
        if let isOnDesktop {
            Button(isOnDesktop ? "Remove from desktop" : "Add to desktop") { actions?.toggleDesktopIcon(entry.item.package) }
        }
        Divider()
        Button("Close") { actions?.closeTopWindow(of: entry.item) }
            .disabled(!running)
    }
}

/// An app's launcher icon from the AppCatalogStore, or a generic glyph while it has none.
struct TaskbarAppIcon: View {
    let icon: NSImage?
    var size: CGFloat = 22

    var body: some View {
        if let icon {
            Image(nsImage: icon)
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fit)
                .frame(width: size, height: size)
        } else {
            PixelIcon("apps", size: size * 0.82)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
                .frame(width: size, height: size)
        }
    }
}

// MARK: - Anchors

/// Frames of taskbar controls in the taskbar's coordinate space, for anchoring popovers and
/// measuring zones.
struct TaskbarAnchorKey: PreferenceKey {
    static let space = "pcmode.taskbar"
    static let defaultValue: [TaskbarAnchor: CGRect] = [:]

    static func reduce(value: inout [TaskbarAnchor: CGRect], nextValue: () -> [TaskbarAnchor: CGRect]) {
        value.merge(nextValue()) { $1 }
    }
}

extension View {
    func taskbarAnchor(_ anchor: TaskbarAnchor) -> some View {
        background(GeometryReader { proxy in
            Color.clear.preference(key: TaskbarAnchorKey.self,
                                   value: [anchor: proxy.frame(in: .named(TaskbarAnchorKey.space))])
        })
    }
}
