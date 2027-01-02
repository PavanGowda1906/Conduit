import ConduitHelpers
import ServiceManagement
import SwiftUI

/// Settings › This Mac: what is missing on this Mac and what to do, and where adb and scrcpy are.
struct ThisMacSection: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @State private var adb: String?
    @Binding var showsPrograms: Bool

    var body: some View {
        let health = MacHealth(facts)
        VStack(alignment: .leading, spacing: 10) {
            PixelSegmentedGroup {
                PixelGroupRow(position: .first) {
                    HStack(spacing: 14) {
                        badge("laptop_mac", on: health.missing.isEmpty)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("What this Mac needs")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(health.summary)
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        PixelPillButton("Check again", icon: "refresh", role: .surface, height: 34, action: check)
                    }
                }
                .settingsRow("What this Mac needs")
                // "Open at login" has its switch above: here only while macOS waits for a yes.
                let items = health.items.filter { $0.kind != .openAtLogin || $0.state == .missing }
                ForEach(items) { item in
                    PixelGroupRow(position: item.id == items.last?.id ? .last : .middle) { row(item) }
                }
            }
            PixelSegmentedGroup {
                PixelGroupRow(position: showsPrograms ? .first : .single) {
                    OpensBelow(title: "Programs Conduit uses", detail: "It finds them by itself", isOpen: $showsPrograms) {}
                }
                if showsPrograms {
                    ToolPathRow(tool: .scrcpy, inUse: env.scrcpy.scrcpyPath, icon: "screen_share", position: .middle,
                                note: "Shows the phone's screen, PC Mode and the camera. Conduit brings its own, which can do more")
                        .settingsRow("scrcpy")
                    ToolPathRow(tool: .adb, inUse: env.scrcpy.adbPath, icon: "usb", position: .last,
                                note: "Talks to the phone over the cable. Leave this empty to find it in the usual places")
                        .settingsRow("adb")
                }
            }
            .padding(.top, 8)
        }
        .onAppear(perform: check)
    }

    /// Only what macOS tells without a question.
    private var facts: MacHealth.Facts {
        var f = MacHealth.Facts()
        f.adbPath = adb ?? env.scrcpy.adbPath
        f.scrcpyPath = env.scrcpy.scrcpyPath
        f.localNetworkRefused = env.lanDiscovery.localNetworkDenied || env.tunnel.localNetworkBlocked
        f.localNetworkUsed = env.tunnel.state == .active && env.tunnel.isWifiRoute
        f.remoteControlAllowed = env.remotePc.isAllowed
        f.accessibility = env.remotePc.canControl
        f.screenRecording = env.remotePc.canShow
        f.opensAtLogin = env.autoConnect.launchAtLogin
        f.loginNeedsApproval = env.autoConnect.launchAtLoginNeedsApproval
        return f
    }

    private func check() {
        env.remotePc.refreshPermissions()
        Task {
            adb = await Task.detached(priority: .utility) { TunnelModel.locateADB() }.value
            // What is missing is not to be looked for.
            if adb == nil || env.scrcpy.scrcpyPath == nil { showsPrograms = true }
        }
    }

    private func fix(_ kind: MacHealth.Kind) {
        switch kind {
        case .accessibility: env.remotePc.requestControl()
        case .screenRecording: env.remotePc.requestShow()
        case .openAtLogin: SMAppService.openSystemSettingsLoginItems()
        case .localNetwork:
            if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork") {
                NSWorkspace.shared.open(url)
            }
        case .adb, .scrcpy: break
        }
    }

    private func row(_ item: MacHealth.Item) -> some View {
        HStack(spacing: 14) {
            PixelIcon(icon(item.state), size: 18, isFilled: true)
                .foregroundStyle(item.state == .missing ? palette.error : item.state == .ready ? palette.primary : palette.outline)
                .frame(width: 40)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                Text(item.detail)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .textSelection(.enabled)
            }
            Spacer()
            if let title = item.fix {
                PixelPillButton(title, icon: "open_in_new", role: .surface, height: 34) { fix(item.kind) }
            }
        }
        .accessibilityElement(children: .contain)
    }

    private func icon(_ state: MacHealth.State) -> String {
        switch state {
        case .ready: return "check_circle"
        case .missing: return "warning"
        case .notNeeded: return "remove"
        case .unknown: return "info"
        }
    }

    private func badge(_ icon: String, on: Bool) -> some View {
        PixelIcon(icon, size: 19, isFilled: on)
            .foregroundStyle(on ? palette.primary : palette.onSurfaceVariant)
            .frame(width: 40, height: 40)
            .background(palette.surfaceContainerLow, in: Circle())
    }
}

/// Where one tool is: the path in use, and a field for another one.
private struct ToolPathRow: View {
    @Environment(\.pixelPalette) private var palette
    let tool: ToolPath
    let inUse: String?
    let icon: String
    let position: PixelSegmentPosition
    let note: String
    @State private var text = ""
    @State private var saved = ""
    @State private var problem: String?

    var body: some View {
        PixelGroupRow(position: position) {
            HStack(alignment: .top, spacing: 14) {
                PixelIcon(icon, size: 19, isFilled: inUse != nil)
                    .foregroundStyle(inUse == nil ? palette.onSurfaceVariant : palette.primary)
                    .frame(width: 40, height: 40)
                    .background(palette.surfaceContainerLow, in: Circle())
                VStack(alignment: .leading, spacing: 6) {
                    Text(tool.rawValue)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    HStack(spacing: 8) {
                        TextField("Found automatically", text: $text)
                            .textFieldStyle(.plain)
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurface)
                            .padding(.horizontal, 14)
                            .frame(height: 34)
                            .background(palette.surfaceContainerLow, in: Capsule())
                            .onSubmit(apply)
                            .onChange(of: text) { _ in problem = nil }
                            .accessibilityLabel("Path of \(tool.rawValue)")
                        PixelPillButton("Apply", role: .surface, height: 34, action: apply)
                            .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines) == saved)
                    }
                    Text(line)
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(problem == nil && inUse != nil ? palette.onSurfaceVariant : palette.error)
                        .textSelection(.enabled)
                    Text(note)
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }
        }
        .onAppear {
            saved = UserDefaults.standard.string(forKey: tool.key.rawValue) ?? ""
            text = saved
        }
    }

    private var line: String {
        if let problem { return problem }
        let now = inUse.map { "In use: \($0)" } ?? "Not found"
        guard !saved.isEmpty, saved != inUse else { return now }
        guard tool.custom() != nil else { return "\(now). The path you set can't be used any more" }
        return "\(now). Your path counts from Conduit's next start"
    }

    private func apply() {
        switch tool.store(text) {
        case .refused(let why): problem = why
        case .automatic: (saved, text) = ("", "")
        case .usable(let path): (saved, text) = (path, path)
        }
    }
}

/// The face of labels and headings, one row among the preferences.
struct InterfaceFontRow: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject private var fonts = InterfaceFontStore.shared
    let position: PixelSegmentPosition

    var body: some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                Text("Aa")
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.primary)
                    .frame(width: 40, height: 40)
                    .background(palette.surfaceContainerLow, in: Circle())
                VStack(alignment: .leading, spacing: 2) {
                    Text("Interface font")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text("For labels and headings. Pop-up panels follow after a restart")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                PixelSegmentedButtons(InterfaceFont.allCases.map { PixelSegment($0, $0.title) },
                                      selection: Binding(get: { fonts.choice }, set: { fonts.choice = $0 }),
                                      fillWidth: false, height: 34, trackColor: palette.surfaceContainerLow)
            }
        }
        .settingsRow("Interface font")
    }
}

/// "Fix over USB" beside a phone permission that is off: one fixed adb command, read back, then the phone is
/// asked again. The row turns green only when the phone itself says so.
struct PermissionFixButton: View {
    @EnvironmentObject private var env: AppEnvironment
    let title: String
    let grant: PhoneSetup.Grant
    @State private var isBusy = false
    private static let toast = ShortcutToast()

    var body: some View {
        // Only the phone in use, and only when the cable proves it.
        let serial = SessionSecretStore.roster.addressable(env.tunnel.cable)
        PixelPillButton(isBusy ? "Asking…" : "Fix over USB", icon: "usb", role: .surface, height: 32) {
            if let serial { fix(serial) }
        }
        .disabled(isBusy || serial == nil)
        .help(serial == nil ? "Plug the phone in over USB to fix this from here" : "Asks Android to allow it, over the cable")
    }

    private func fix(_ serial: String) {
        isBusy = true
        let (env, title, grant) = (env, title, grant)
        Task {
            let after = await Task.detached(priority: .userInitiated) { () -> [PhoneSetup.Grant: Bool]? in
                guard let adb = TunnelModel.locateADB() else { return nil }
                return await PhoneSetupController.grant([grant], adb: adb, serial: serial, allowBridge: false)
            }.value
            isBusy = false
            switch after?[grant] {
            case true?: Self.toast.show(icon: "check_circle", title: "\(title) is on", detail: "Waiting for the phone to confirm.")
            case false?: Self.toast.show(icon: "warning", title: "The phone refused that", detail: grant.onPhone)
            case nil: Self.toast.show(icon: "link_off", title: "adb couldn't reach the phone", detail: "Check the cable and USB debugging.")
            }
            env.notifications.refreshPermissions()
            try? await Task.sleep(for: .milliseconds(1500))
            env.notifications.refreshPermissions()
        }
    }
}
