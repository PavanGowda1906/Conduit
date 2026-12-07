import AppKit
import ConduitHelpers
import SwiftUI

/// Polls the Rust core's transfer registry (running transfers plus ones that ended in the last
/// few seconds, with how they ended) and turns it into progress rows and a rolling throughput
/// series. Polls 4x a second while anything is listed, once a second while idle and connected,
/// and not at all while idle and disconnected. Names and byte counts only.
@MainActor
final class TransferMonitor: ObservableObject {
    struct Row: Identifiable, Equatable {
        enum State: Equatable { case running, done, failed }
        let snapshot: TransferSnapshot
        let state: State
        var id: UInt64 { snapshot.id }
    }

    @Published private(set) var rows: [Row] = []
    @Published private(set) var meter = TransferRateMeter(capacity: 120)
    /// The user closed the panel: stay hidden until the current batch ends.
    @Published var dismissed = false { didSet { publishVisibility() } }
    /// Mirrors the Files view's Privacy Blur: blur file names in the floating panel too.
    @Published var privacyBlur = false

    /// Fires when the panel should appear (`true`) or go away (`false`).
    var onVisibleChange: ((Bool) -> Void)?

    private var client: ConduitClient?
    private var connected = false
    private var loop: Task<Void, Never>?
    private var shownVisible = false

    private static let fastPoll: UInt64 = 250_000_000
    private static let idlePoll: UInt64 = 1_000_000_000

    var running: [TransferSnapshot] { rows.filter { $0.state == .running }.map(\.snapshot) }

    func attach(_ client: ConduitClient) {
        self.client = client
        restart()
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        loop?.cancel()
        loop = nil
        client = nil
        // Nothing polls any more: clear the rows so the panel doesn't stick on screen.
        apply([], now: ProcessInfo.processInfo.systemUptime)
    }

    func connectionChanged(active: Bool) {
        guard active != connected else { return }
        connected = active
        restart()
    }

    private func restart() {
        loop?.cancel()
        guard client != nil else { return }
        loop = Task { [weak self] in await self?.run() }
    }

    private func run() async {
        while !Task.isCancelled {
            guard let client else { return }
            let items = await Task.detached(priority: .utility) { client.vfsActiveTransfers() }.value
            if Task.isCancelled { return }
            apply(items, now: ProcessInfo.processInfo.systemUptime)
            let busy = !rows.isEmpty
            if !busy && !connected { return }
            try? await Task.sleep(nanoseconds: busy ? Self.fastPoll : Self.idlePoll)
        }
    }

    private func apply(_ items: [ActiveTransferItem], now: TimeInterval) {
        // Idle: touch nothing, so the hidden panel never re-renders.
        guard !(items.isEmpty && rows.isEmpty) else { return }
        let newRows = items.map { item in
            Row(
                snapshot: TransferSnapshot(id: item.id, name: item.name, toMac: item.direction == .toMac,
                                           totalBytes: item.totalBytes, doneBytes: item.doneBytes),
                state: Self.state(item.state)
            )
        }
        if rows.isEmpty && !newRows.isEmpty { meter.reset() }
        // Ended rows still count: a file that finished between two polls adds its last bytes.
        meter.record(newRows.map(\.snapshot), at: now)
        // Running first, then the ones that just ended.
        let ordered = newRows.filter { $0.state == .running } + newRows.filter { $0.state != .running }
        if ordered != rows { rows = ordered }
        if rows.isEmpty && dismissed { dismissed = false }
        publishVisibility()
    }

    private static func state(_ s: TransferState) -> Row.State {
        switch s {
        case .running: return .running
        case .done: return .done
        case .failed: return .failed
        }
    }

    private func publishVisibility() {
        let visible = !rows.isEmpty && !dismissed
        guard visible != shownVisible else { return }
        shownVisible = visible
        onVisibleChange?(visible)
    }
}

// MARK: - View

struct TransferActivityView: View {
    @ObservedObject var monitor: TransferMonitor
    @ObservedObject private var theme = PixelThemeStore.shared
    var onClose: () -> Void

    private static let maxRows = 4

    var body: some View {
        let palette = theme.currentAppKitPalette
        let running = monitor.running
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                PixelIcon(running.isEmpty ? "check_circle" : "sync_alt", size: 18, isFilled: true)
                    .foregroundStyle(palette.primary)
                    .frame(width: 30, height: 30)
                    .background(Circle().fill(palette.surfaceContainerLow))
                VStack(alignment: .leading, spacing: 1) {
                    Text(title(running: running.count))
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle(running))
                        .font(PixelTypography.numeric(11, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer(minLength: 8)
                Button(action: onClose) {
                    PixelIcon("close", size: 16)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(width: 26, height: 26)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .help("Hide until these transfers finish")
            }

            TransferSpeedGraph(series: monitor.meter.series, capacity: monitor.meter.capacity, palette: palette)
                .frame(height: 64)

            VStack(spacing: 10) {
                ForEach(monitor.rows.prefix(Self.maxRows)) { row in
                    TransferRowView(row: row, meter: monitor.meter, palette: palette, blurName: monitor.privacyBlur)
                }
                if monitor.rows.count > Self.maxRows {
                    Text("+\(monitor.rows.count - Self.maxRows) more")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .padding(16)
        .frame(width: 380)
        .environment(\.pixelPalette, palette)
    }

    private func title(running: Int) -> String {
        switch running {
        case 0: return "Transfer finished"
        case 1: return "Transferring 1 file"
        default: return "Transferring \(running) files"
        }
    }

    private func subtitle(_ running: [TransferSnapshot]) -> String {
        guard !running.isEmpty else { return "Peak \(TransferRateMeter.formatRate(TransferSpeedGraph.smoothed(monitor.meter.series).max() ?? 0))" }
        let done = running.reduce(UInt64(0)) { $0 + $1.doneBytes }
        let total = running.reduce(UInt64(0)) { $0 + $1.totalBytes }
        return "\(TransferRateMeter.formatRate(monitor.meter.currentSpeed)) · "
            + "\(FormatHelpers.formatBytes(done)) of \(FormatHelpers.formatBytes(total))"
    }
}

/// Rolling throughput graph: newest sample at the right edge, scaled to the window's peak.
struct TransferSpeedGraph: View {
    let series: [Double]
    let capacity: Int
    let palette: PixelPalette

    var body: some View {
        Canvas { context, size in
            let rect = CGRect(origin: .zero, size: size)
            context.fill(Path(roundedRect: rect, cornerRadius: 14), with: .color(palette.surfaceContainerLow))
            // Quarter grid lines.
            for i in 1...3 {
                let y = size.height * CGFloat(i) / 4
                var line = Path()
                line.move(to: CGPoint(x: 10, y: y))
                line.addLine(to: CGPoint(x: size.width - 10, y: y))
                context.stroke(line, with: .color(palette.outlineVariant.opacity(0.5)), lineWidth: 0.5)
            }
            // Polls land on chunk boundaries, so single samples jitter; draw a 3-sample average.
            let series = Self.smoothed(series)
            guard series.count >= 2 else { return }
            let peak = max(series.max() ?? 0, 1)
            let inset: CGFloat = 6
            let plotHeight = size.height - inset * 2
            let step = size.width / CGFloat(max(capacity - 1, 1))
            let startX = size.width - step * CGFloat(series.count - 1)
            let points = series.enumerated().map { i, v in
                CGPoint(x: startX + step * CGFloat(i), y: inset + plotHeight * (1 - CGFloat(v / peak)))
            }
            var line = Path()
            line.addLines(points)
            var area = line
            area.addLine(to: CGPoint(x: points[points.count - 1].x, y: size.height))
            area.addLine(to: CGPoint(x: points[0].x, y: size.height))
            area.closeSubpath()
            context.clip(to: Path(roundedRect: rect, cornerRadius: 14))
            context.fill(area, with: .linearGradient(
                Gradient(colors: [palette.primary.opacity(0.35), palette.primary.opacity(0.02)]),
                startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)
            ))
            context.stroke(line, with: .color(palette.primary),
                           style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
        }
        .overlay(alignment: .topLeading) {
            if series.count >= 2 {
                Text(TransferRateMeter.formatRate(Self.smoothed(series).max() ?? 0))
                    .font(PixelTypography.numeric(10, weight: .medium))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .padding(.horizontal, 10)
                    .padding(.top, 6)
            }
        }
        .accessibilityLabel("Transfer speed graph")
        .accessibilityValue(TransferRateMeter.formatRate(series.last ?? 0))
    }
}

extension TransferSpeedGraph {
    static func smoothed(_ values: [Double]) -> [Double] {
        values.indices.map { i in
            let window = values[max(0, i - 2)...i]
            return window.reduce(0, +) / Double(window.count)
        }
    }
}

struct TransferRowView: View {
    let row: TransferMonitor.Row
    let meter: TransferRateMeter
    let palette: PixelPalette
    let blurName: Bool

    var body: some View {
        let s = row.snapshot
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 8) {
                PixelIcon(s.toMac ? "arrow_downward" : "arrow_upward", size: 14)
                    .foregroundStyle(palette.primary)
                Text(s.name.isEmpty ? "File" : s.name)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .blur(radius: blurName ? 6 : 0)
                Spacer(minLength: 6)
                Text(trailing)
                    .font(PixelTypography.numeric(11, weight: .semibold))
                    .foregroundStyle(row.state == .failed ? palette.error : palette.onSurfaceVariant)
            }
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule().fill(palette.surfaceContainerHighest)
                    Capsule()
                        .fill(row.state == .failed ? palette.error : palette.primary)
                        .frame(width: max(6, geo.size.width * CGFloat(row.state == .done ? 1 : s.fraction)))
                        .animation(.linear(duration: 0.25), value: s.doneBytes)
                }
            }
            .frame(height: 6)
            Text(caption)
                .font(PixelTypography.numeric(10, weight: .regular))
                .foregroundStyle(palette.onSurfaceVariant)
        }
        .accessibilityElement(children: .combine)
    }

    private var trailing: String {
        switch row.state {
        case .done: return "Done"
        case .failed: return "Failed"
        case .running: return "\(Int((row.snapshot.fraction * 100).rounded(.down)))%"
        }
    }

    private var caption: String {
        let s = row.snapshot
        let direction = s.toMac ? "To Mac" : "To phone"
        let sizes = "\(FormatHelpers.formatBytes(s.doneBytes)) of \(FormatHelpers.formatBytes(s.totalBytes))"
        guard row.state == .running else { return "\(direction) · \(sizes)" }
        var parts = [direction, sizes]
        if let speed = meter.speed(of: s.id) { parts.append(TransferRateMeter.formatRate(speed)) }
        if let left = meter.secondsRemaining(s) { parts.append(TransferRateMeter.formatRemaining(left)) }
        return parts.joined(separator: " · ")
    }
}

// MARK: - Panel

/// Non-activating floating panel, bottom centre of the main screen, shown while files move
/// between the Mac and the phone (bottom-left is the handoff toast, bottom-right the screenshot
/// preview, top-right the alert toasts).
@MainActor
final class TransferProgressPanel: NSPanel {
    private let monitor: TransferMonitor
    private let hosting: SizeReportingHostingView<TransferActivityView>
    private let background = NSVisualEffectView()

    private static let margin: CGFloat = 14
    private static let radius: CGFloat = 24

    init(monitor: TransferMonitor) {
        self.monitor = monitor
        weak var weakMonitor = monitor
        hosting = SizeReportingHostingView(rootView: TransferActivityView(monitor: monitor) {
            weakMonitor?.dismissed = true
        })
        PixelFonts.registerIfNeeded()
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: 380, height: 200),
            styleMask: [.nonactivatingPanel, .borderless],
            backing: .buffered,
            defer: false
        )
        isFloatingPanel = true
        level = .statusBar
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        animationBehavior = .utilityWindow

        background.material = .hudWindow
        background.blendingMode = .behindWindow
        background.state = .active
        background.maskImage = Self.roundedMask(radius: Self.radius)
        contentView = background
        hosting.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: background.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: background.bottomAnchor),
        ])
        hosting.onSizeChange = { [weak self] in self?.refit() }
    }

    required init?(coder: NSCoder) { nil }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    func update(visible: Bool) {
        if visible {
            appearance = PixelThemeStore.shared.nsAppearance
            refit()
            orderFrontRegardless()
        } else {
            orderOut(nil)
        }
    }

    private func refit() {
        let size = hosting.fittingSize
        guard size.width > 0, size.height > 0 else { return }
        setContentSize(size)
        guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
        let visible = screen.visibleFrame
        setFrameOrigin(NSPoint(x: visible.midX - size.width / 2, y: visible.minY + Self.margin))
    }

    private static func roundedMask(radius: CGFloat) -> NSImage {
        let edge = radius * 2 + 1
        let image = NSImage(size: NSSize(width: edge, height: edge), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}

/// Reports content size changes so the panel can refit as rows come and go.
final class SizeReportingHostingView<Content: View>: NSHostingView<Content> {
    var onSizeChange: (() -> Void)?

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        onSizeChange?()
    }
}
