import AppKit
import Combine
import ConduitHelpers
import SwiftUI

/// Observable state behind the PixelOS QR pairing panel.
@MainActor
final class PairingQRPanelModel: ObservableObject {
    enum Phase: Equatable {
        case loading
        case listening(uri: String, port: UInt16, expiresAt: Date)
        case completed(deviceName: String, sasCode: String)
        case error(String)
    }

    enum ConnectionProgress: Equatable {
        case connecting
        case connected(route: String)
        case failed(String)
    }

    @Published var phase: Phase = .loading
    @Published var interfaces: [PairingInterfaceOption] = []
    @Published var selectedInterfaceId: String?
    @Published var connection: ConnectionProgress = .connecting
    @Published var copied = false
    /// False once the panel closes, which removes the 1 s countdown timeline (no idle wakeups).
    @Published var isPresented = false
    /// Rendered once per URI; the countdown re-evaluates every second.
    @Published var qrImage: NSImage?

    var onCancel: (() -> Void)?
    var onRetry: (() -> Void)?
    var onPairViaCode: (() -> Void)?
    var onSelectInterface: ((PairingInterfaceOption) -> Void)?
    var onClose: (() -> Void)?

    var selectedInterface: PairingInterfaceOption? {
        interfaces.first { $0.id == selectedInterfaceId } ?? interfaces.first
    }

    var currentUri: String? {
        if case .listening(let uri, _, _) = phase { return uri }
        return nil
    }

    func copyCode() {
        guard let uri = currentUri else { return }
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(uri, forType: .string)
        // Mark transient/concealed so clipboard managers don't retain the one-time token.
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
        PixelHaptics.tap()
        withAnimation(PixelMotion.fastSpatial) {
            copied = true
        }
        let uriAtCopy = uri
        copiedRevertTask?.cancel()
        copiedRevertTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_600_000_000)
            guard !Task.isCancelled, let self, self.currentUri == uriAtCopy else { return }
            withAnimation(PixelMotion.fastSpatial) {
                self.copied = false
            }
        }
    }

    private var copiedRevertTask: Task<Void, Never>?
}

/// Floating AppKit panel hosting the SwiftUI `PairingQRPanelView`: `CIQRCodeGenerator` bitmap on
/// a white quiet-zone card, live 120 s countdown, active interface badge + switcher, Copy Code
/// fallback, Retry, and the 6-digit SAS confirmation state.
@MainActor
final class PairingQRPanelController: NSObject, NSWindowDelegate {
    private var panel: NSPanel?
    private let model = PairingQRPanelModel()
    private var themeCancellable: AnyCancellable?
    private var isTerminalState = false
    private var isAnimatingClose = false

    var isVisible: Bool { panel?.isVisible == true }

    func showLoading(
        interfaces: [PairingInterfaceOption],
        selectedInterfaceId: String?,
        onCancel: @escaping () -> Void,
        onRetry: @escaping () -> Void,
        onPairViaCode: @escaping () -> Void,
        onSelectInterface: @escaping (PairingInterfaceOption) -> Void
    ) {
        model.onCancel = onCancel
        model.onRetry = onRetry
        model.onPairViaCode = onPairViaCode
        model.onSelectInterface = onSelectInterface
        model.onClose = { [weak self] in self?.closePressed() }
        model.interfaces = interfaces
        model.selectedInterfaceId = selectedInterfaceId ?? interfaces.first?.id
        model.copied = false
        model.connection = .connecting
        model.phase = .loading
        isTerminalState = false
        presentPanel(ensurePanel())
    }

    func showListening(uri: String, interface: PairingInterfaceOption, port: UInt16, ttlSeconds: TimeInterval = 120) {
        isTerminalState = false
        model.selectedInterfaceId = interface.id
        model.copied = false
        model.qrImage = Self.renderQr(uri)
        model.phase = .listening(uri: uri, port: port, expiresAt: Date().addingTimeInterval(ttlSeconds))
        presentPanel(ensurePanel())
    }

    private static func renderQr(_ uri: String) -> NSImage? {
        guard let cg = QrCodeRenderer.makeCGImage(from: uri, scale: 10.0) else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
    }

    func showCompleted(deviceName: String, sasCode: String) {
        isTerminalState = true
        model.qrImage = nil
        model.connection = .connecting
        model.phase = .completed(deviceName: deviceName, sasCode: sasCode)
        presentPanel(ensurePanel())
    }

    /// Updates the post-pairing tunnel status row without re-activating the panel.
    func updateConnection(_ progress: PairingQRPanelModel.ConnectionProgress) {
        guard case .completed = model.phase, model.connection != progress else { return }
        model.connection = progress
    }

    func showError(_ message: String) {
        isTerminalState = true
        model.qrImage = nil
        model.phase = .error(message)
        presentPanel(ensurePanel())
    }

    func bringToFront() {
        presentPanel(ensurePanel())
    }

    func dismiss() {
        isTerminalState = true
        model.onCancel = nil
        animatedClose()
    }

    /// Title-bar close button: spring the panel out first, then close (which runs `windowWillClose`).
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        animatedClose()
        return false
    }

    private func animatedClose() {
        guard let panel else { return }
        guard panel.isVisible else {
            panel.close()
            return
        }
        guard !isAnimatingClose else { return }
        isAnimatingClose = true
        PixelPanelMotion.springOut(panel, offset: CGVector(dx: 0, dy: -10), scale: 0.96) { [weak self, weak panel] in
            guard let self, self.isAnimatingClose else { return }
            self.isAnimatingClose = false
            panel?.close()
        }
    }

    func windowWillClose(_ notification: Notification) {
        model.isPresented = false
        if !isTerminalState {
            isTerminalState = true
            let cancelHandler = model.onCancel
            model.onCancel = nil
            cancelHandler?()
        }
    }

    private func closePressed() {
        if !isTerminalState {
            isTerminalState = true
            let cancelHandler = model.onCancel
            model.onCancel = nil
            cancelHandler?()
        }
        animatedClose()
    }

    private func presentPanel(_ window: NSPanel) {
        applyTheme(to: window)
        model.isPresented = true
        let appearing = !window.isVisible || isAnimatingClose
        if !window.isVisible {
            centerOnActiveScreen(window)
        }
        NSApp.activate(ignoringOtherApps: true)
        window.orderFrontRegardless()
        window.makeKeyAndOrderFront(nil)
        if appearing {
            isAnimatingClose = false
            // Native CASpringAnimation enter at the panel screen's refresh rate.
            PixelPanelMotion.springIn(window, offset: CGVector(dx: 0, dy: -12), scale: 0.96)
        }
    }

    private func applyTheme(to window: NSWindow) {
        let theme = PixelThemeStore.shared
        window.appearance = theme.nsAppearance
        window.backgroundColor = theme.currentAppKitPalette.nsSurface
    }

    private func centerOnActiveScreen(_ window: NSWindow) {
        let targetScreen = NSScreen.main ?? window.screen ?? NSScreen.screens.first
        guard let visible = targetScreen?.visibleFrame else {
            window.center()
            return
        }
        let size = window.frame.size
        window.setFrameOrigin(NSPoint(x: visible.midX - size.width * 0.5, y: visible.midY - size.height * 0.5))
    }

    private func ensurePanel() -> NSPanel {
        if let existing = panel { return existing }
        PixelFonts.registerIfNeeded()

        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 440, height: 640),
            styleMask: [.titled, .closable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        panel.title = "Pair Phone via QR"
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isMovableByWindowBackground = true
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        panel.delegate = self

        let hosting = NSHostingController(rootView: PairingQRPanelView(model: model, theme: PixelThemeStore.shared))
        hosting.sizingOptions = [.preferredContentSize]
        panel.contentViewController = hosting
        self.panel = panel

        themeCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self, weak panel] _ in
            Task { @MainActor [weak self, weak panel] in
                guard let self, let panel else { return }
                self.applyTheme(to: panel)
            }
        }
        return panel
    }
}

// MARK: - SwiftUI content

private struct PairingQRPanelView: View {
    @ObservedObject var model: PairingQRPanelModel
    @ObservedObject var theme: PixelThemeStore
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = theme.palette(forSystemColorScheme: colorScheme)
        PairingQRPanelContent(model: model)
            .environment(\.pixelPalette, palette)
            .frame(width: 440)
            .background(palette.surface)
    }
}

private struct PairingQRPanelContent: View {
    @ObservedObject var model: PairingQRPanelModel
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        VStack(spacing: 18) {
            header
            interfaceRow

            switch model.phase {
            case .loading:
                qrCard { ProgressView().controlSize(.large) }
                Text("Starting encrypted pairing listener…")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                buttons(primary: nil)
            case .listening(_, let port, let expiresAt):
                listening(port: port, expiresAt: expiresAt)
            case .completed(let deviceName, let sasCode):
                completed(deviceName: deviceName, sasCode: sasCode)
            case .error(let message):
                errorState(message)
            }
        }
        .padding(.horizontal, 26)
        .padding(.top, 34)
        .padding(.bottom, 24)
    }

    // MARK: Header

    private var header: some View {
        HStack(spacing: 12) {
            ZStack {
                Circle()
                    .fill(palette.primaryContainer)
                    .frame(width: 42, height: 42)
                PixelIcon("qr_code_2", size: 22, isFilled: true)
                    .foregroundStyle(palette.onPrimaryContainer)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text("Pair via QR")
                    .font(PixelTypography.titleLarge)
                    .foregroundStyle(palette.onSurface)
                Text("Encrypted Wi-Fi · Protocol v3 PFS")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            Spacer()
        }
    }

    // MARK: Interface badge + switcher

    @ViewBuilder
    private var interfaceRow: some View {
        if let selected = model.selectedInterface {
            let canSwitch = model.interfaces.count > 1 && !isTerminal
            if canSwitch {
                // Connected filter chips: the selected highlight glides between interfaces.
                ScrollView(.horizontal, showsIndicators: false) {
                    PixelGlideScope("pairing.interface") {
                        HStack(spacing: 8) {
                            ForEach(model.interfaces) { option in
                                PixelFilterChip(
                                    option.badge,
                                    icon: icon(for: option.kind),
                                    isSelected: option.id == selected.id
                                ) {
                                    guard option.id != selected.id else { return }
                                    model.onSelectInterface?(option)
                                }
                            }
                        }
                        .padding(.vertical, 2)
                    }
                }
                .animation(PixelMotion.fastSpatial, value: model.selectedInterfaceId)
                .help("Choose which local network the phone should reach this Mac on")
            } else {
                HStack(spacing: 8) {
                    interfaceBadge(selected, showChevron: false)
                    Spacer(minLength: 0)
                }
            }
        }
    }

    private func interfaceBadge(_ option: PairingInterfaceOption, showChevron: Bool) -> some View {
        HStack(spacing: 6) {
            PixelIcon(icon(for: option.kind), size: 15, isFilled: true)
                .foregroundStyle(option.kind == .wifi ? palette.primary : palette.onSurfaceVariant)
            Text(option.badge)
                .font(PixelTypography.numeric(12, weight: .semibold))
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
            if showChevron {
                PixelIcon("expand_more", size: 15)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(palette.surfaceContainerHigh, in: Capsule())
    }

    private func icon(for kind: LanEndpointHelpers.InterfaceKind) -> String {
        switch kind {
        case .wifi: return "wifi"
        case .ethernet: return "lan"
        case .bridge: return "hub"
        case .tether: return "cable"
        }
    }

    // MARK: Phases

    @ViewBuilder
    private func listening(port: UInt16, expiresAt: Date) -> some View {
        if model.isPresented {
            listeningTimeline(port: port, expiresAt: expiresAt)
        }
    }

    private func listeningTimeline(port: UInt16, expiresAt: Date) -> some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            let remaining = max(0, Int(ceil(expiresAt.timeIntervalSince(context.date))))
            VStack(spacing: 16) {
                qrCard {
                    if remaining > 0, let image = model.qrImage {
                        Image(nsImage: image)
                            .interpolation(.none)
                            .resizable()
                            .aspectRatio(1, contentMode: .fit)
                    } else {
                        VStack(spacing: 8) {
                            PixelIcon("schedule", size: 30)
                            Text("Code expired")
                                .font(PixelTypography.labelLarge)
                        }
                        .foregroundStyle(Color.black.opacity(0.6))
                    }
                }

                HStack(spacing: 8) {
                    countdownPill(remaining)
                    Text("Port \(port)")
                        .font(PixelTypography.numeric(11, weight: .medium))
                        .foregroundStyle(palette.onSurfaceVariant)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(palette.surfaceContainerLow, in: Capsule())
                }

                Text(remaining > 0
                     ? "Open Conduit on your phone, tap Scan Mac QR, and point the camera at this code."
                     : "This pairing window closed. Retry to generate a new code.")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)

                if remaining > 0 {
                    HStack(spacing: 10) {
                        PixelPillButton(model.copied ? "Copied" : "Copy Code",
                                        icon: model.copied ? "check" : "content_copy",
                                        role: .tonal, height: 40, fillWidth: true) {
                            model.copyCode()
                        }
                        PixelPillButton("Cancel", icon: "close", role: .surface, height: 40, fillWidth: true) {
                            model.onClose?()
                        }
                    }
                } else {
                    buttons(primary: ("Retry", "refresh", { model.onRetry?() }))
                }
            }
        }
    }

    @ViewBuilder
    private func completed(deviceName: String, sasCode: String) -> some View {
        VStack(spacing: 16) {
            VStack(spacing: 14) {
                HStack(spacing: 8) {
                    PixelIcon("check_circle", size: 20, isFilled: true)
                        .foregroundStyle(palette.primary)
                    Text("Paired with \(deviceName)")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                }

                Text("Confirm this security code matches your phone")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)

                HStack(spacing: 6) {
                    ForEach(Array(sasCode.enumerated()), id: \.offset) { idx, ch in
                        if idx == 3 { Spacer().frame(width: 8) }
                        Text(String(ch))
                            .font(PixelTypography.numeric(28, weight: .bold))
                            .foregroundStyle(palette.onPrimaryContainer)
                            .frame(width: 40, height: 52)
                            .background(palette.primaryContainer,
                                        in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    }
                }
                .textSelection(.enabled)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Security code \(sasCode.map(String.init).joined(separator: " "))")
            }
            .padding(.vertical, 22)
            .padding(.horizontal, 18)
            .frame(maxWidth: .infinity)
            .background(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 28, style: .continuous))

            connectionRow

            buttons(primary: ("Done", "check", { model.onClose?() }))
        }
    }

    @ViewBuilder
    private var connectionRow: some View {
        HStack(spacing: 10) {
            switch model.connection {
            case .connecting:
                ProgressView().controlSize(.small)
                Text("Connecting encrypted tunnel…")
                    .foregroundStyle(palette.onSurfaceVariant)
            case .connected(let route):
                PixelIcon("lock", size: 16, isFilled: true)
                    .foregroundStyle(palette.primary)
                Text("Connected · \(route)")
                    .foregroundStyle(palette.onSurface)
            case .failed(let message):
                PixelIcon("warning", size: 16, isFilled: true)
                    .foregroundStyle(palette.onErrorContainer)
                Text(message)
                    .foregroundStyle(palette.onErrorContainer)
                    .lineLimit(2)
            }
            Spacer(minLength: 0)
        }
        .font(PixelTypography.labelLarge)
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(connectionBackground, in: Capsule())
        .animation(PixelMotion.defaultEffects, value: model.connection)
    }

    private var connectionBackground: Color {
        if case .failed = model.connection { return palette.errorContainer }
        return palette.surfaceContainerLow
    }

    @ViewBuilder
    private func errorState(_ message: String) -> some View {
        VStack(spacing: 14) {
            HStack(alignment: .top, spacing: 10) {
                PixelIcon("error", size: 20, isFilled: true)
                    .foregroundStyle(palette.onErrorContainer)
                Text(message)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onErrorContainer)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .padding(16)
            .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 20, style: .continuous))

            Text("Join Wi-Fi, turn on the phone's hotspot, or connect Ethernet / USB tether, then Retry.")
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurfaceVariant)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)

            buttons(primary: ("Retry", "refresh", { model.onRetry?() }), showCodeFallback: true)
        }
    }

    // MARK: Building blocks

    private var isTerminal: Bool {
        switch model.phase {
        case .completed, .error: return true
        case .loading, .listening: return false
        }
    }

    /// White quiet-zone card: keeps black-on-white contrast in Dark Mode so Camera2/ZXing scans reliably.
    private func qrCard<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        ZStack {
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .fill(Color.white)
            content()
                .padding(22)
        }
        .frame(width: 280, height: 280)
        .shadow(color: Color.black.opacity(palette.isDark ? 0.35 : 0.12), radius: 18, y: 6)
        .padding(.vertical, 4)
    }

    private func countdownPill(_ remaining: Int) -> some View {
        let urgent = remaining <= 15
        return HStack(spacing: 6) {
            PixelIcon("schedule", size: 14, isFilled: true)
            Text(remaining > 0 ? String(format: "%d:%02d", remaining / 60, remaining % 60) : "Expired")
                .font(PixelTypography.numeric(12, weight: .semibold))
                .monospacedDigit()
                .contentTransition(.numericText(countsDown: true))
                .animation(PixelMotion.defaultSpatial, value: remaining)
        }
        .foregroundStyle(urgent ? palette.onErrorContainer : palette.onPrimaryContainer)
        .padding(.horizontal, 12)
        .padding(.vertical, 5)
        .background(urgent ? palette.errorContainer : palette.primaryContainer, in: Capsule())
        .animation(PixelMotion.defaultEffects, value: urgent)
    }

    @ViewBuilder
    private func buttons(primary: (String, String, () -> Void)?, showCodeFallback: Bool = false) -> some View {
        VStack(spacing: 10) {
            if let primary {
                PixelPillButton(primary.0, icon: primary.1, role: .primary, height: 42, fillWidth: true, action: primary.2)
            }
            HStack(spacing: 10) {
                if showCodeFallback {
                    PixelPillButton("Pair via Code", icon: "key", role: .tonal, height: 38, fillWidth: true) {
                        model.onPairViaCode?()
                    }
                }
                if primary == nil || showCodeFallback {
                    PixelPillButton("Close", icon: "close", role: .surface, height: 38, fillWidth: true) {
                        model.onClose?()
                    }
                }
            }
        }
    }

}
