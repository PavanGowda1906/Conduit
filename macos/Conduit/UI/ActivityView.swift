import AppKit
import ConduitHelpers
import SwiftUI

/// Rolling feed of this session's file transfers, screenshots and handoffs. Oldest at the top,
/// newest at the bottom: the newest entry is open with a small preview and its actions, the
/// rest are one-line briefs that open on click. Memory only; cleared when Conduit quits.
struct ActivityView: View {
    @ObservedObject var store: ActivityStore
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    /// Older entries the user opened. The newest is always open (derived, not stored).
    @State private var opened: Set<UInt64> = []

    private static let bottomID = "activity.bottom"

    var body: some View {
        let entries = store.log.entries
        VStack(alignment: .leading, spacing: 16) {
            header(count: entries.count)
            if entries.isEmpty {
                emptyState
            } else {
                feed(entries)
            }
        }
        .padding(.horizontal, 28)
        .padding(.top, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    // MARK: Header

    private func header(count: Int) -> some View {
        HStack(alignment: .top) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 10) {
                    Text("Activity")
                        .font(PixelTypography.headlineMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(count == 1 ? "1 event" : "\(count) events")
                        .font(PixelTypography.numeric(12, weight: .semibold))
                        .foregroundStyle(palette.primary)
                        .pixelNumericTransition(value: count)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 4)
                        .background(palette.surfaceContainerHigh, in: Capsule())
                }
                Text("Transfers, screenshots and handoffs from this session. Newest at the bottom.")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            Spacer()
            PixelPillButton("Clear", icon: "delete", role: .tonal, height: 36) {
                opened.removeAll()
                store.clear()
            }
            .disabled(count == 0)
        }
    }

    private var emptyState: some View {
        VStack(spacing: 10) {
            PixelIcon("history", size: 34)
                .foregroundStyle(palette.onSurfaceVariant)
                .frame(width: 64, height: 64)
                .background(Circle().fill(palette.surfaceContainerHigh))
            Text("Nothing yet")
                .font(PixelTypography.titleMedium)
                .foregroundStyle(palette.onSurface)
            Text("Files you move, phone screenshots, and links or text you share between your Mac and phone show up here.")
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 380)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(.bottom, PixelLayout.floatingNavClearance)
    }

    // MARK: Feed

    private func feed(_ entries: [ActivityLog<ActivityItem>.Entry]) -> some View {
        let newest = entries.last?.id
        return ScrollViewReader { proxy in
            ScrollView {
                // A minute-level clock for "5 min ago"; only the labels depend on it.
                TimelineView(.periodic(from: .now, by: 30)) { timeline in
                    LazyVStack(spacing: 6) {
                        ForEach(entries) { entry in
                            let isOpen = entry.id == newest || opened.contains(entry.id)
                            ActivityEntryView(
                                entryID: entry.id,
                                item: entry.payload,
                                when: ActivityLog<ActivityItem>.ago(entry.date, now: timeline.date),
                                isOpen: isOpen,
                                isNewest: entry.id == newest,
                                blur: env.fileBrowser.privacyBlurEnabled,
                                store: store
                            ) {
                                guard entry.id != newest else { return }
                                withAnimation(PixelMotion.defaultSpatial) {
                                    if opened.contains(entry.id) { opened.remove(entry.id) } else { opened.insert(entry.id) }
                                }
                            }
                            .id(entry.id)
                        }
                    }
                    .frame(maxWidth: 760)
                    .frame(maxWidth: .infinity)
                }
                Color.clear.frame(height: PixelLayout.floatingNavClearance).id(Self.bottomID)
            }
            .onAppear { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
            .onChange(of: newest) { _ in
                withAnimation(PixelMotion.defaultSpatial) { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
            }
            // The newest entry grows after it appears (graph, files, buttons): keep it in view.
            .onChange(of: Self.shape(of: entries.last?.payload)) { _ in
                withAnimation(PixelMotion.defaultSpatial) { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
            }
        }
    }
}

extension ActivityView {
    /// Changes when an entry's height does (not on every progress tick).
    static func shape(of item: ActivityItem?) -> String {
        switch item {
        case .transfer(let t)?:
            return "t\(t.files.count)-\(t.isRunning)-\(t.series.count >= 2)-\(t.receipt?.files.count ?? -1)"
        case .screenshot(_, let status)?:
            return "s\(status != nil)"
        default:
            return ""
        }
    }
}

// MARK: - One entry

private struct ActivityEntryView: View {
    let entryID: UInt64
    let item: ActivityItem
    let when: String
    let isOpen: Bool
    let isNewest: Bool
    let blur: Bool
    @ObservedObject var store: ActivityStore
    let onToggle: () -> Void

    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @State private var hovering = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            brief
            if isOpen { preview }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, isOpen ? 14 : 9)
        .pixelSurface(
            isOpen ? palette.surfaceContainerHigh : (hovering ? palette.surfaceContainer : palette.surfaceContainerLow),
            in: RoundedRectangle(cornerRadius: isOpen ? 20 : 14, style: .continuous)
        )
        .contentShape(Rectangle())
        .onTapGesture(perform: onToggle)
        .onHover { hovering = $0 }
        .help(isNewest ? "" : (isOpen ? "Click to fold" : "Click to open"))
    }

    // MARK: Brief line

    private var brief: some View {
        let d = describe()
        return HStack(spacing: 10) {
            PixelIcon(d.icon, size: 15, isFilled: true)
                .foregroundStyle(d.failed ? palette.error : palette.primary)
                .frame(width: 28, height: 28)
                .background(Circle().fill(isOpen ? palette.surfaceContainerLow : palette.surfaceContainerHigh))
            Text(d.title)
                .font(PixelTypography.labelLarge)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
                .layoutPriority(1)
            Text(d.detail)
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurfaceVariant)
                .lineLimit(1)
                .truncationMode(.middle)
                .blur(radius: blur && d.detailIsPrivate ? 5 : 0)
            Spacer(minLength: 8)
            Text(when)
                .font(PixelTypography.numeric(11, weight: .regular))
                .foregroundStyle(palette.onSurfaceVariant)
                .fixedSize()
            if !isNewest {
                PixelIcon(isOpen ? "expand_less" : "expand_more", size: 16)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
        }
    }

    private struct Description {
        var icon: String
        var title: String
        var detail: String
        var failed = false
        /// The detail shows a name, link or text: blurred under Privacy Blur.
        var detailIsPrivate = true
    }

    private func describe() -> Description {
        switch item {
        case .transfer(let t):
            let n = t.files.count
            let what = n == 1 ? "File" : "\(n) files"
            let allFailed = n > 0 && t.failedCount == n || (t.receipt?.failed ?? false)
            let title: String
            if t.isRunning {
                title = t.toMac ? "Receiving \(what.lowercased())" : t.toPhone ? "Sending \(what.lowercased())" : "Moving \(what.lowercased())"
            } else if allFailed {
                title = "Transfer failed"
            } else {
                title = t.toMac ? "\(what) to Mac" : t.toPhone ? "\(what) to phone" : "\(what) moved"
            }
            let names = t.files.prefix(2).map(\.name).joined(separator: ", ") + (n > 2 ? " +\(n - 2)" : "")
            let size = t.totalBytes > 0 ? " · " + FormatHelpers.formatBytes(t.totalBytes) : ""
            return Description(
                icon: allFailed ? "error" : t.toMac ? "arrow_downward" : t.toPhone ? "arrow_upward" : "swap_vert",
                title: title, detail: (names.isEmpty ? (t.receipt?.detail ?? "") : names) + size, failed: allFailed
            )
        case .screenshot(let s, _):
            return Description(icon: "screenshot", title: "Screenshot from phone",
                               detail: "\(s.width) × \(s.height) · \(FormatHelpers.formatBytes(s.sizeBytes))",
                               detailIsPrivate: false)
        case .screenCopy(let width, let height, let bytes):
            return Description(icon: "screenshot", title: "Phone screen copied",
                               detail: "\(width) × \(height) · \(FormatHelpers.formatBytes(UInt64(bytes)))",
                               detailIsPrivate: false)
        case .link(let url, let incoming):
            return Description(icon: "link", title: incoming ? "Link from phone" : "Link sent to phone",
                               detail: url.host ?? url.absoluteString)
        case .text(let text, _):
            return Description(icon: "chat", title: "Text from phone",
                               detail: text.replacingOccurrences(of: "\n", with: " "))
        case .clipboard(let count, let copied):
            return Description(icon: "content_paste", title: copied ? "Phone clipboard copied" : "Phone clipboard not copied",
                               detail: count == 1 ? "1 character" : "\(count) characters", failed: !copied,
                               detailIsPrivate: false)
        }
    }

    // MARK: Preview

    @ViewBuilder
    private var preview: some View {
        switch item {
        case .transfer(let t):
            transferPreview(t)
        case .screenshot(let s, let status):
            screenshotPreview(s, status: status)
        case .screenCopy:
            Text("The picture was put on the Mac clipboard. Paste it where you need it.")
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurfaceVariant)
        case .link(let url, _):
            VStack(alignment: .leading, spacing: 10) {
                Text(url.absoluteString)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(3)
                    .textSelection(.enabled)
                    .blur(radius: blur ? 6 : 0)
                HStack(spacing: 6) {
                    chip("Open", primary: true) {
                        // Re-validated at the point of use: only http(s) ever opens.
                        if let safe = HandoffUrlPolicy.validated(url.absoluteString) { NSWorkspace.shared.open(safe) }
                    }
                    chip("Copy", primary: false) {
                        _ = env.clipboard.writeHandoffText(url.absoluteString, status: "Copied link")
                    }
                }
            }
        case .text(let text, _):
            VStack(alignment: .leading, spacing: 10) {
                Text(text)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(6)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .background(RoundedRectangle(cornerRadius: 12).fill(palette.surfaceContainerLow))
                    .blur(radius: blur ? 6 : 0)
                chip("Copy", primary: true) {
                    _ = env.clipboard.writeHandoffText(text, status: "Copied text")
                }
            }
        case .clipboard(let count, let copied):
            Text(copied
                 ? "\(count) characters from the phone were put on the Mac clipboard."
                 : "The phone's clipboard arrived but could not be put on the Mac clipboard.")
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    private func transferPreview(_ t: TransferActivity) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            // Files too small to measure a speed get no (flat, 0 B/s) graph.
            if t.series.count >= 2 && t.peak > 1 {
                TransferSpeedGraph(series: t.series, capacity: max(t.series.count, 2), palette: palette)
                    .frame(height: 52)
            }
            Text(summary(t))
                .font(PixelTypography.numeric(11, weight: .regular))
                .foregroundStyle(palette.onSurfaceVariant)
            VStack(spacing: 6) {
                ForEach(t.files.prefix(4)) { f in
                    HStack(spacing: 8) {
                        PixelIcon(f.toMac ? "arrow_downward" : "arrow_upward", size: 13)
                            .foregroundStyle(palette.primary)
                        Text(f.name.isEmpty ? "File" : f.name)
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .blur(radius: blur ? 5 : 0)
                        Spacer(minLength: 6)
                        Text(fileStatus(f))
                            .font(PixelTypography.numeric(11, weight: .semibold))
                            .foregroundStyle(f.state == .failed ? palette.error : palette.onSurfaceVariant)
                    }
                }
                if t.files.count > 4 {
                    Text("+\(t.files.count - 4) more")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            if let receipt = t.receipt {
                if receipt.failed || receipt.failure != nil {
                    Text(receipt.detail)
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(palette.error)
                }
                if !receipt.files.isEmpty {
                    TransferReceiptActions(receipt: receipt, palette: palette)
                }
            }
        }
    }

    private func summary(_ t: TransferActivity) -> String {
        var parts = ["\(FormatHelpers.formatBytes(t.doneBytes)) of \(FormatHelpers.formatBytes(t.totalBytes))"]
        if t.peak > 1 { parts.append("peak \(TransferRateMeter.formatRate(t.peak))") }
        if let end = t.endedAt {
            let seconds = max(1, Int(end.timeIntervalSince(t.startedAt).rounded()))
            parts.append(seconds < 60 ? "\(seconds) s" : "\(seconds / 60) min \(seconds % 60) s")
        }
        if let receipt = t.receipt, !receipt.files.isEmpty { parts.append("Downloads/Conduit") }
        return parts.joined(separator: " · ")
    }

    private func fileStatus(_ f: TransferActivity.File) -> String {
        switch f.state {
        case .done: return FormatHelpers.formatBytes(f.totalBytes)
        case .failed: return "Failed"
        case .running:
            let pct = f.totalBytes == 0 ? 100 : Int(Double(f.doneBytes) / Double(f.totalBytes) * 100)
            return "\(min(100, pct))%"
        }
    }

    private func screenshotPreview(_ s: ScreenshotInfo, status: String?) -> some View {
        HStack(alignment: .top, spacing: 14) {
            if let image = ActivityThumbnails.image(for: s) {
                Image(nsImage: image)
                    .resizable()
                    .aspectRatio(contentMode: .fit)
                    .frame(maxWidth: 120, maxHeight: 180)
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .blur(radius: blur ? 10 : 0)
            }
            VStack(alignment: .leading, spacing: 8) {
                Text(s.name)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(2)
                    .truncationMode(.middle)
                    .blur(radius: blur ? 5 : 0)
                HStack(spacing: 6) {
                    chip("Copy", primary: true) { run(s) { await $0.copyFromHistory($1) } }
                    chip("Save to Desktop", primary: false) { run(s) { await $0.saveFromHistory($1) } }
                }
                if let status {
                    Text(status)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }
        }
    }

    /// Runs a screenshot action and shows its result on the row.
    private func run(_ s: ScreenshotInfo,
                     _ action: @escaping @MainActor (ScreenshotHandoffController, ScreenshotInfo) async -> String) {
        let id = entryID
        store.update(id) { $0 = .screenshot(s, status: "Working…") }
        let controller = env.screenshotHandoff
        Task { @MainActor in
            let result = await action(controller, s)
            store.update(id) { $0 = .screenshot(s, status: result) }
        }
    }

    private func chip(_ title: String, primary: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(PixelTypography.labelMedium)
                .lineLimit(1)
                .foregroundStyle(primary ? palette.onPrimary : palette.onSurface)
                .padding(.horizontal, 12)
                .frame(height: 26)
                .background(Capsule().fill(primary ? palette.primary : palette.surfaceContainerHighest))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
    }
}

/// Decoded screenshot previews (the phone's small JPEG), so scrolling doesn't re-decode them.
@MainActor
private enum ActivityThumbnails {
    private static let cache = NSCache<NSNumber, NSImage>()

    static func image(for s: ScreenshotInfo) -> NSImage? {
        let key = NSNumber(value: s.mediaId)
        if let hit = cache.object(forKey: key) { return hit }
        guard let image = NSImage(data: s.previewJpeg) else { return nil }
        cache.setObject(image, forKey: key)
        return image
    }
}
