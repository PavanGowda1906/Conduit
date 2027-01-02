import AppKit
import ConduitHelpers
import SwiftUI

// What appears on the Files page only when it is needed: the bar of a selection, the line about
// what was just done, the running copies, and what the phone's storage holds.

/// At the bottom left, over the list: it never moves a row under the pointer.
struct FilesBottomBar: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var selection: FilePicker
    @ObservedObject var jobs: FileJobs
    /// The list as shown.
    let files: [FileItem]
    /// The phone has more of this kind than the list holds yet.
    let hasMore: Bool
    let isBlurred: Bool
    let download: ([FileItem]) -> Void
    let delete: ([FileItem]) -> Void

    var body: some View {
        let picked = selection.picked.isEmpty ? [] : files.filter { selection.picked.contains($0.path) }
        let motion: AnyTransition = PixelMotion.reduceMotion
            ? .opacity : .move(edge: .bottom).combined(with: .opacity)
        VStack(alignment: .leading, spacing: 10) {
            if let note = jobs.note {
                noteLine(note)
                    .id(note.id)
                    .transition(motion)
            }
            if !picked.isEmpty {
                bar(picked)
                    .transition(motion)
            }
        }
        .animation(PixelMotion.defaultSpatial, value: picked.isEmpty)
        .animation(PixelMotion.defaultSpatial, value: jobs.note)
    }

    private func bar(_ picked: [FileItem]) -> some View {
        HStack(spacing: 8) {
            RoundButton(icon: "close", help: "Clear selection (Esc)") { selection.clear() }
            Text(PhoneFiles.selectionText(picked))
                .font(PixelTypography.numeric(13, weight: .medium))
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: 240, alignment: .leading)
                .fixedSize(horizontal: true, vertical: false)
                .blur(radius: isBlurred && picked.count == 1 ? 6 : 0)
                .padding(.trailing, 6)
            if picked.count < files.count {
                PixelPillButton(hasMore ? "Select all shown" : "Select all", role: .surface, height: 36) { selection.selectAll(files.map(\.path)) }
            }
            PixelPillButton("Download", icon: "download", role: .surface, height: 36) { download(picked) }
            PixelPillButton("Delete", icon: "delete", role: .destructive, height: 36) { delete(picked) }
                .disabled(!PhoneFiles.mayDelete(picked))
        }
        .padding(8)
        .pixelSurface(palette.surfaceContainerHighest, in: Capsule())
        .shadow(color: .black.opacity(0.18), radius: 10, y: 3)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Selection")
    }

    private func noteLine(_ note: FileJobs.Note) -> some View {
        HStack(spacing: 10) {
            if note.isBusy {
                ProgressView().controlSize(.small)
            } else {
                PixelIcon(note.isError ? "error" : "check_circle", size: 18, isFilled: true)
                    .foregroundStyle(note.isError ? palette.error : palette.primary)
            }
            Text(note.text)
                .font(PixelTypography.labelLarge)
                .foregroundStyle(palette.onSurface)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
                .blur(radius: isBlurred ? 6 : 0)
            if note.canUndo {
                PixelPillButton("Undo", role: .surface, height: 28) { jobs.undo(note) }
            }
            if !note.isBusy {
                RoundButton(icon: "close", help: "Dismiss") { jobs.show(nil) }
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, note.isBusy ? 14 : 6)
        .padding(.vertical, 6)
        .frame(minHeight: 40)
        .frame(maxWidth: 460, alignment: .leading)
        .fixedSize(horizontal: true, vertical: false)
        .pixelSurface(palette.surfaceContainerHighest, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .shadow(color: .black.opacity(0.18), radius: 10, y: 3)
    }
}

private struct RoundButton: View {
    @Environment(\.pixelPalette) private var palette
    let icon: String
    let help: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: 17)
                .foregroundStyle(palette.onSurfaceVariant)
                .frame(width: 30, height: 30)
                .contentShape(Circle())
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
        .help(help)
        .accessibilityLabel(help)
    }
}

/// "Transferring…" in the header while something is copied; a click shows each copy with Cancel.
struct FileJobsPill: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var jobs: FileJobs
    let isBlurred: Bool
    @State private var isOpen = false

    var body: some View {
        if !jobs.jobs.isEmpty {
            Button { isOpen.toggle() } label: {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(jobs.jobs.contains(where: \.isWaiting) ? "Waiting for the phone" : "Transferring…")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.primary)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(palette.surfaceContainerHigh, in: Capsule())
                .contentShape(Capsule())
            }
            .buttonStyle(PixelTactileButtonStyle())
            .help("Show or cancel")
            .popover(isPresented: $isOpen, arrowEdge: .bottom) {
                FileJobsList(jobs: jobs, isBlurred: isBlurred)
                    .modifier(SolidInGlass())
            }
        }
    }
}

struct FileJobsList: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var jobs: FileJobs
    let isBlurred: Bool
    private static let shown = 6

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(jobs.jobs.prefix(Self.shown)) { job in
                HStack(spacing: 12) {
                    PixelIcon(job.toPhone ? "arrow_upward" : "arrow_downward", size: 18)
                        .foregroundStyle(palette.primary)
                    VStack(alignment: .leading, spacing: 5) {
                        Text(job.title)
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .blur(radius: isBlurred ? 6 : 0)
                        LevelBar(fraction: job.fraction, color: palette.primary)
                        Text("\(job.toPhone ? "To phone" : "To Mac") · \(job.detail)")
                            .font(PixelTypography.numeric(11, weight: .regular))
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(1)
                    }
                    PixelPillButton("Cancel", role: .tonal, height: 30) { jobs.cancel(job.id) }
                        .disabled(job.isStopping)
                }
            }
            if jobs.jobs.count > Self.shown {
                Text("+\(jobs.jobs.count - Self.shown) more")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
        }
        .padding(16)
        .frame(width: 360)
        .background(palette.surfaceContainer)
    }
}

/// "120 GB free of 256 GB" under the page's title; a click shows what the storage holds.
struct FilesStorageLine: View {
    @Environment(\.pixelPalette) private var palette
    let storage: StorageInfo
    let overview: FileOverview
    /// Goes to that media tab.
    let show: (MediaCategory) -> Void
    @State private var isOpen = false

    var body: some View {
        Button { isOpen.toggle() } label: {
            HStack(spacing: 2) {
                Text("\(FormatHelpers.formatBytes(storage.freeBytes)) free of \(FormatHelpers.formatBytes(storage.totalBytes))")
                    .font(PixelTypography.numeric(13, weight: .medium))
                    .pixelNumericTransition(value: storage.freeBytes)
                PixelIcon("expand_more", size: 15)
            }
            .foregroundStyle(palette.onSurfaceVariant)
            .contentShape(Rectangle())
        }
        .buttonStyle(PixelPlainButtonStyle())
        .help("What is on the phone")
        .popover(isPresented: $isOpen, arrowEdge: .bottom) {
            FilesStoragePanel(storage: storage, overview: overview) {
                isOpen = false
                show($0)
            }
            .modifier(SolidInGlass())
        }
    }
}

struct FilesStoragePanel: View {
    @Environment(\.pixelPalette) private var palette
    let storage: StorageInfo
    @ObservedObject var overview: FileOverview
    let show: (MediaCategory) -> Void

    var body: some View {
        let fraction = FormatHelpers.storageProgress(used: storage.usedBytes, total: storage.totalBytes)
        VStack(alignment: .leading, spacing: 10) {
            Text(PhoneFiles.usedText(used: storage.usedBytes, total: storage.totalBytes))
                .font(PixelTypography.numeric(14, weight: .semibold))
                .foregroundStyle(palette.onSurface)
            LevelBar(fraction: fraction, color: fraction > 0.9 ? palette.error : palette.primary)
            VStack(spacing: 2) {
                ForEach(FileOverview.kinds) { kind in
                    FilesStorageRow(kind: kind, count: overview.counts[kind.name]) { show(kind.category) }
                }
            }
            .padding(.horizontal, -8)
        }
        .padding(16)
        .frame(width: 280)
        .background(palette.surfaceContainer)
        .task { await overview.load() }
    }
}

private struct FilesStorageRow: View {
    @Environment(\.pixelPalette) private var palette
    let kind: FileOverview.Kind
    let count: Int?
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                PixelIcon(kind.icon, size: 18)
                    .foregroundStyle(palette.onSurfaceVariant)
                Text(kind.name)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                Text(count.map(PhoneFiles.grouped) ?? "…")
                    .font(PixelTypography.numeric(13, weight: .medium))
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .padding(.horizontal, 8)
            .frame(height: 34)
            .background(palette.onSurface.opacity(hovering ? 0.06 : 0), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(12)))
        .onHover { hovering = $0 }
        .help("Show in \(kind.name)")
    }
}

private struct LevelBar: View {
    @Environment(\.pixelPalette) private var palette
    let fraction: Double
    let color: Color

    var body: some View {
        GeometryReader { box in
            ZStack(alignment: .leading) {
                Capsule().fill(palette.surfaceContainerHighest)
                Capsule().fill(color)
                    .frame(width: box.size.width * min(1, max(0, fraction)))
            }
        }
        .frame(height: 6)
        .animation(PixelMotion.defaultEffects, value: fraction)
        .accessibilityElement()
        .accessibilityLabel("Progress")
        .accessibilityValue("\(Int(min(1, max(0, fraction)) * 100)) percent")
    }
}

/// The page's keys (⌘A, Esc, Space, ⌘⌫), only while its window is in front and no text is typed.
struct FilesKeys: NSViewRepresentable {
    let context: () -> FilesKey.Context
    let action: (FilesKey) -> Void

    func makeNSView(context: Context) -> KeyView { KeyView() }

    func updateNSView(_ view: KeyView, context: Context) {
        view.context = self.context
        view.action = action
    }

    static func dismantleNSView(_ view: KeyView, coordinator: ()) { view.stop() }

    final class KeyView: NSView {
        var context: () -> FilesKey.Context = { .init() }
        var action: (FilesKey) -> Void = { _ in }
        private var monitor: Any?

        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            stop()
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                let taken = MainActor.assumeIsolated { self?.handle(event) ?? false }
                return taken ? nil : event
            }
        }

        func stop() {
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
        }

        /// Reads the key's code and its modifiers; nothing is kept.
        func handle(_ event: NSEvent) -> Bool {
            guard let window, event.window === window, window.isKeyWindow, !event.isARepeat else { return false }
            var state = context()
            state.isBusyElsewhere = window.attachedSheet != nil || window.firstResponder is NSText
            state.isKeyboardNavigating = PixelKeyboardModality.shared.isKeyboardNavigating
            let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
            guard let key = FilesKey.action(keyCode: event.keyCode, character: event.charactersIgnoringModifiers,
                                            command: flags.contains(.command), otherModifiers: !flags.subtracting(.command).isEmpty,
                                            in: state) else { return false }
            action(key)
            return true
        }
    }
}
