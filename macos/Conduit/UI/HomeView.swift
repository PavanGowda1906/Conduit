import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// Dashboard with device header and live status cards.
struct HomeView: View {
    @EnvironmentObject private var env: AppEnvironment

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                deviceHeader
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 300), spacing: 16)], spacing: 16) {
                    batteryCard
                    storageCard
                    nowPlayingCard
                    clipboardCard
                    if let call = env.telemetry.call, call.enabled, call.phase != .idle {
                        callCard(call)
                    }
                }
                quickLaunchRow
            }
            .padding(24)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            env.fileBrowser.loadStorageSummary()
        }
    }

    // MARK: - Device Header

    @ViewBuilder
    private var deviceHeader: some View {
        HStack(spacing: 12) {
            Image(systemName: "iphone")
                .font(.title)
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(env.tunnel.peerDescription ?? "No device connected")
                    .font(.title3.weight(.semibold))
                HStack(spacing: 8) {
                    statusBadge
                    if let ms = env.tunnel.lastPingMillis, env.tunnel.state == .active {
                        Text("\(ms) ms")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            Spacer()
            Button(env.tunnel.state == .disconnected ? "Connect" : "Disconnect") {
                if env.tunnel.state == .disconnected {
                    env.tunnel.connect()
                } else {
                    env.tunnel.disconnect()
                }
            }
            .controlSize(.regular)
        }
    }

    @ViewBuilder
    private var statusBadge: some View {
        let label = stateLabel(env.tunnel.state)
        let color: Color = env.tunnel.state == .active ? .green : (env.tunnel.state == .disconnected ? .secondary : .orange)
        HStack(spacing: 4) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(label)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    // MARK: - Battery Card

    @ViewBuilder
    private var batteryCard: some View {
        card(title: "Battery", icon: "battery.75percent") {
            if let bat = env.telemetry.battery {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("\(bat.levelPct)%")
                            .font(.title2.weight(.semibold).monospacedDigit())
                        if bat.isCharging {
                            Image(systemName: "bolt.fill")
                                .foregroundStyle(.green)
                        }
                    }
                    HStack(spacing: 12) {
                        if bat.isCharging {
                            let source = TelemetryStore.chargeSourceLabel(bat.chargeSource)
                            Text("Charging\(source.isEmpty ? "" : " (\(source))")")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Text(FormatHelpers.formatTemperature(bat.tempTenthsC))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            } else {
                Text("Not connected")
                    .foregroundStyle(.secondary)
            }
        }
    }

    // MARK: - Storage Card

    @ViewBuilder
    private var storageCard: some View {
        card(title: "Storage", icon: "internaldrive") {
            if let s = env.fileBrowser.storage {
                VStack(alignment: .leading, spacing: 8) {
                    ProgressView(value: FormatHelpers.storageProgress(used: s.usedBytes, total: s.totalBytes))
                        .tint(FormatHelpers.storageProgress(used: s.usedBytes, total: s.totalBytes) > 0.9 ? .red : .accentColor)
                    HStack {
                        Text("\(FormatHelpers.formatBytes(s.usedBytes)) used of \(FormatHelpers.formatBytes(s.totalBytes))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Spacer()
                        Text("\(FormatHelpers.formatBytes(s.freeBytes)) free")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    HStack(spacing: 8) {
                        mountButton
                        if env.mounts.mountedURL != nil {
                            Button {
                                env.mounts.openInFinder()
                            } label: {
                                Label("Open in Finder", systemImage: "folder")
                            }
                            .controlSize(.small)
                        }
                    }
                }
            } else {
                Text("Not connected")
                    .foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder
    private var mountButton: some View {
        let mounted = env.mounts.mountedURL != nil
        Button {
            if mounted { env.mounts.unmount() } else { env.mounts.mount() }
        } label: {
            Label(mounted ? "Eject" : "Mount in Finder",
                  systemImage: mounted ? "eject" : "externaldrive")
        }
        .controlSize(.small)
        .disabled(env.mounts.isBusy || (!mounted && env.tunnel.state != .active))
    }

    // MARK: - Now Playing Card

    @ViewBuilder
    private var nowPlayingCard: some View {
        card(title: "Now Playing", icon: "music.note") {
            if let m = env.telemetry.media, m.available, !m.title.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 10) {
                        if let jpeg = m.artworkJpeg, let img = NSImage(data: jpeg) {
                            Image(nsImage: img)
                                .resizable()
                                .aspectRatio(contentMode: .fill)
                                .frame(width: 48, height: 48)
                                .cornerRadius(6)
                        }
                        VStack(alignment: .leading, spacing: 2) {
                            Text(m.title)
                                .font(.subheadline.weight(.medium))
                                .lineLimit(1)
                            if !m.artist.isEmpty {
                                Text(m.artist)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }
                    }
                    HStack(spacing: 12) {
                        Button { env.telemetry.prev() } label: {
                            Image(systemName: "backward.fill")
                        }
                        .disabled(!m.canPrev)
                        Button { env.telemetry.togglePlayPause() } label: {
                            Image(systemName: m.isPlaying ? "pause.fill" : "play.fill")
                        }
                        Button { env.telemetry.next() } label: {
                            Image(systemName: "forward.fill")
                        }
                        .disabled(!m.canNext)
                    }
                    .buttonStyle(.borderless)
                    .onAppear {
                        if m.artworkJpeg == nil {
                            env.telemetry.refreshWithArtwork()
                        }
                    }
                }
            } else {
                Text("Nothing playing")
                    .foregroundStyle(.secondary)
            }
        }
    }

    // MARK: - Clipboard Card

    @ViewBuilder
    private var clipboardCard: some View {
        card(title: "Super Clipboard", icon: "doc.on.clipboard") {
            VStack(alignment: .leading, spacing: 8) {
                Toggle("Auto-Sync", isOn: Binding(
                    get: { env.clipboard.autoSyncEnabled },
                    set: { env.clipboard.autoSyncEnabled = $0 }
                ))
                .toggleStyle(.switch)
                .controlSize(.small)
                HStack(spacing: 8) {
                    Button("Push to Phone") { env.clipboard.pushToPhone() }
                        .controlSize(.small)
                        .disabled(env.tunnel.state != .active)
                    Button("Pull from Phone") { env.clipboard.pullFromPhone() }
                        .controlSize(.small)
                        .disabled(env.tunnel.state != .active)
                }
                if !env.clipboard.statusLine.isEmpty {
                    Text(env.clipboard.statusLine)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    // MARK: - Call Card

    @ViewBuilder
    private func callCard(_ call: CallInfo) -> some View {
        card(title: "Call", icon: "phone.fill") {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text(call.phase == .ringing ? (call.isIncoming ? "Incoming Call" : "Outgoing Call") : "On Call")
                        .font(.subheadline.weight(.medium))
                    Spacer()
                    if call.phase == .ringing {
                        Image(systemName: "phone.fill.arrow.down.left")
                            .foregroundStyle(.green)
                    }
                }
                if call.canControl {
                    HStack(spacing: 8) {
                        if call.phase == .ringing, call.isIncoming {
                            Button { env.telemetry.answerCall() } label: {
                                Label("Answer", systemImage: "phone.fill")
                            }
                            .controlSize(.small)
                            .tint(.green)
                        }
                        Button { env.telemetry.endCall() } label: {
                            Label("End", systemImage: "phone.down.fill")
                        }
                        .controlSize(.small)
                        .tint(.red)
                    }
                }
            }
        }
    }

    // MARK: - Quick Launch Row

    @ViewBuilder
    private var quickLaunchRow: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Quick Launch")
                .font(.headline)
            HStack(spacing: 12) {
                quickButton("Mirror", icon: "rectangle.on.rectangle", disabled: !env.scrcpy.isAvailable) {
                    toggleScrcpy(.screen, ScrcpyConfig(mode: .screen(.preset(.balanced)), windowTitle: "Conduit — Phone"))
                }
                quickButton("PC Mode", icon: "desktopcomputer", disabled: !env.scrcpy.isAvailable) {
                    toggleScrcpy(.desktop, ScrcpyConfig(mode: .desktop(env.scrcpy.desktopOptions), windowTitle: "Conduit — PC Mode"))
                }
                quickButton("Phone Camera", icon: "camera", disabled: !env.scrcpy.isAvailable) {
                    env.camera.toggle()
                }
                quickButton(env.telemetry.isRinging ? "Stop Ring" : "Ring Phone",
                            icon: env.telemetry.isRinging ? "bell.slash" : "bell.badge",
                            disabled: env.tunnel.state != .active) {
                    env.telemetry.toggleRing()
                }
            }
        }
    }

    @ViewBuilder
    private func quickButton(_ title: String, icon: String, disabled: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 4) {
                Image(systemName: icon)
                    .font(.title3)
                Text(title)
                    .font(.caption2)
            }
            .frame(width: 80, height: 56)
        }
        .buttonStyle(.bordered)
        .disabled(disabled)
    }

    // MARK: - Helpers

    private func card<Content: View>(title: String, icon: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Label(title, systemImage: icon)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.secondary)
            content()
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
    }

    private func toggleScrcpy(_ key: ScrcpySessionKey, _ config: ScrcpyConfig) {
        if env.scrcpy.isRunning(key) {
            env.scrcpy.stop(key)
        } else {
            Task { try? await env.scrcpy.start(key, config: config) }
        }
    }

    private func stateLabel(_ s: ConnState) -> String {
        switch s {
        case .disconnected: return "Disconnected"
        case .ensuringForward: return "Setting up ADB…"
        case .startingService: return "Starting service…"
        case .connecting: return "Connecting…"
        case .handshaking: return "Authenticating…"
        case .active: return "Connected"
        case .reconnecting: return "Reconnecting…"
        }
    }
}
