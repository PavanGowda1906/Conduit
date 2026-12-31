import ConduitHelpers
import SwiftUI

/// The app shown in the Apps page's Details sheet, and the phone it is on.
struct AppDetailsTarget: Identifiable {
    let app: AppInfo
    /// Everything asked for here goes to this phone or nowhere.
    let peer: String?
    var id: String { app.package }
}

/// One app: what it is, what it holds, what it may do, and what can be done with it. The phone is
/// asked when the sheet opens; the answers stay in memory.
struct AppDetailsSheet: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @Environment(\.dismiss) private var dismiss

    let target: AppDetailsTarget
    /// What the Apps page does itself, after this sheet has closed.
    let open: (AppsView.OpenWay) -> Void
    let openAppInfo: () -> Void
    let uninstall: () -> Void

    private enum Answer {
        case asking
        case known(PhoneAppDetails)
        case failed(String)
    }

    private enum Question: String, Identifiable {
        case forceStop, clearCache
        var id: String { rawValue }
    }

    @State private var answer = Answer.asking
    @State private var question: Question?
    @State private var busy = false
    @State private var cacheCleared = false
    @State private var note: (text: String, isError: Bool)?

    private var app: AppInfo { target.app }
    private var name: String { app.label.isEmpty ? app.package : app.label }
    private var isValid: Bool { AndroidName.isValidPackage(app.package) }
    private var details: PhoneAppDetails? {
        if case .known(let d) = answer { return d }
        return nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            identity
            openRow
            if let note { noteLine(note.text, isError: note.isError) }
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    card("About") { about }
                    card("Storage") { storage }
                    card("Permissions") { permissions }
                    card("Manage") { manage }
                }
            }
            .frame(height: 340)

            HStack {
                Spacer()
                PixelPillButton("Close", role: .surface, height: 38) { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(24)
        .frame(width: 600)
        .background(palette.surfaceContainerHigh)
        .confirmationDialog(questionTitle, isPresented: Binding(get: { question != nil }, set: { if !$0 { question = nil } }),
                            titleVisibility: .visible, presenting: question) { asked in
            Button(asked == .forceStop ? "Force stop" : "Clear cache", role: .destructive) { run(asked) }
            Button("Cancel", role: .cancel) { question = nil }
        } message: { asked in
            Text(asked == .forceStop
                ? "This ends everything \(name) is doing on the phone, and what isn't saved there is lost. Its data stays. It may not notify you until it is opened again."
                : "This deletes only cached files that \(name) can download again. Accounts, settings and data stay.")
        }
        .onChange(of: env.pairing.pairedPeerId) { if $0 != target.peer { dismiss() } }
        .task {
            env.appLibrary.measure(list: env.appCatalog.appsVersion)
            await load()
        }
    }

    // MARK: Head

    private var identity: some View {
        HStack(spacing: 14) {
            Group {
                if let icon = env.appCatalog.icons[app.package] {
                    Image(nsImage: icon).resizable().interpolation(.high)
                } else {
                    ZStack {
                        palette.surfaceContainerLow
                        PixelIcon("apps", size: 24, isFilled: true).foregroundStyle(palette.onSurfaceVariant)
                    }
                }
            }
            .frame(width: 56, height: 56)
            .clipShape(RoundedRectangle(cornerRadius: 15, style: .continuous))

            VStack(alignment: .leading, spacing: 3) {
                Text(name)
                    .font(PixelTypography.titleLarge)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                Text(app.package)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                HStack(spacing: 6) {
                    AppBadge(app.isSystem ? "System app" : "Downloaded")
                    if env.appWindows.isOpen(app.package) { AppBadge("In a window", isAccent: true) }
                    if env.appLibrary.isPinned(app.package) { AppBadge("Pinned", isAccent: true) }
                }
                .padding(.top, 3)
            }
            Spacer(minLength: 0)
        }
    }

    private var openRow: some View {
        HStack(spacing: 8) {
            if !env.appWindows.isOpen(app.package) {
                openButton("Open here", "desktop_windows", .window, role: .primary)
                    .disabled(!env.scrcpy.isAvailable || !isValid)
                openButton("Wide window", "screen_rotation", .landscape)
                    .disabled(!env.scrcpy.isAvailable || !isValid)
            }
            openButton("On phone", "smartphone", .phone)
                .disabled(!isValid)
            if env.canOpenInPcMode {
                openButton("PC Mode", "aspect_ratio", .pcMode)
                    .disabled(!isValid)
            }
            Spacer(minLength: 0)
        }
    }

    private func openButton(_ title: String, _ icon: String, _ way: AppsView.OpenWay, role: PixelPillButton.Role = .surface) -> some View {
        PixelPillButton(title, icon: icon, role: role, height: 34) {
            dismiss()
            open(way)
        }
    }

    // MARK: Cards

    @ViewBuilder
    private var about: some View {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        ForEach(AppDetailsText.about(version: app.versionName, lastUpdateMs: app.lastUpdateMs, isSystem: app.isSystem,
                                     details: details, now: now)) { row($0.name, $0.value) }
        switch answer {
        case .asking: waiting("Asking the phone…")
        case .known: EmptyView()
        case .failed(let why): caption(why)
        }
    }

    @ViewBuilder
    private var storage: some View {
        if cacheCleared {
            text("Cache cleared. Android updates its size figures on its own schedule.")
        } else if let size = env.appLibrary.sizes[app.package] {
            row("App", AppDetailsText.size(size.app))
            row("Data", AppDetailsText.size(size.data))
            row("Cache", AppDetailsText.size(size.cache))
            row("Total", AppDetailsText.size(size.total))
            caption("As Android last measured it; figures refresh on the phone's own schedule.")
        } else {
            switch env.appLibrary.sizesState {
            case .notLoaded, .loading: waiting("Measuring…")
            case .loaded: text("Android hasn't measured this app yet.")
            case .failed: text("Sizes are unavailable: the phone didn't report them.")
            }
        }
    }

    @ViewBuilder
    private var permissions: some View {
        switch answer {
        case .asking:
            waiting("Reading permissions…")
        case .failed:
            // "About" says why.
            text("Not known right now.")
        case .known(let d):
            let allowed = d.grantedGroups
            if allowed.isEmpty {
                text("No sensitive permissions are allowed.")
            } else {
                Text("Allowed")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 116), spacing: 6, alignment: .leading)], alignment: .leading, spacing: 6) {
                    ForEach(allowed, id: \.self) { AppBadge($0, isAccent: true) }
                }
            }
            caption(AppDetailsText.permissions(d))
        }
    }

    private var manage: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 8)], spacing: 8) {
            manageButton("App info", "info") {
                dismiss()
                openAppInfo()
            }
            .help("Opens Android's page about this app on the phone's screen")
            manageButton("Force stop…", "block") { question = .forceStop }
                .disabled(busy || !PhoneAppCommands.canForceStop(package: app.package))
                .help(app.package == PhoneAppCommands.companionPackage
                    ? "Conduit on the phone keeps this Mac connected" : "Stops every process of the app. Its data stays.")
            manageButton("Clear cache…", "cleaning_services") { question = .clearCache }
                .disabled(busy || !knowsCacheOnly)
                .help(knowsCacheOnly
                    ? "Deletes only cached files the app can download again. Accounts, settings and data stay."
                    : PhoneAppInspector.clearCacheNeedsNewerAndroid)
            manageButton(env.appLibrary.isPinned(app.package) ? "Unpin" : "Pin to top", "push_pin") {
                if !env.appLibrary.togglePin(app.package) { note = (AppsView.pinsAreFull, true) }
            }
            if PhoneAppCommands.canUninstall(package: app.package, isSystem: app.isSystem) {
                manageButton("Uninstall…", "delete", role: .destructive) {
                    dismiss()
                    uninstall()
                }
                .disabled(busy)
                .help("Removes the app and its data from the phone, after asking")
            }
        }
        .disabled(!isValid)
    }

    /// The phone said which Android it runs; without a word from it, it is asked before clearing.
    private var knowsCacheOnly: Bool {
        env.tunnel.peer.map { Int($0.sdkInt) >= PhoneShellCommand.clearCacheMinimumSdk } ?? true
    }

    private func manageButton(_ title: String, _ icon: String, role: PixelPillButton.Role = .surface,
                              action: @escaping () -> Void) -> some View {
        PixelPillButton(title, icon: icon, role: role, height: 34, fillWidth: true, action: action)
    }

    // MARK: Pieces

    private func card(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title)
                .font(PixelTypography.labelLarge)
                .foregroundStyle(palette.onSurfaceVariant)
                .accessibilityAddTraits(.isHeader)
                .padding(.leading, 4)
            VStack(alignment: .leading, spacing: 8, content: content)
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        }
    }

    private func row(_ name: String, _ value: String) -> some View {
        HStack(spacing: 12) {
            Text(name)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
            Spacer(minLength: 12)
            Text(value)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
        }
        .accessibilityElement(children: .combine)
    }

    private func text(_ s: String) -> some View {
        Text(s)
            .font(PixelTypography.bodyMedium)
            .foregroundStyle(palette.onSurface)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func caption(_ s: String) -> some View {
        Text(s)
            .font(PixelTypography.labelSmall)
            .foregroundStyle(palette.onSurfaceVariant)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func waiting(_ s: String) -> some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(s)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    private func noteLine(_ s: String, isError: Bool) -> some View {
        HStack(spacing: 8) {
            PixelIcon(isError ? "warning" : "check", size: 17)
            Text(s)
                .font(PixelTypography.bodyMedium)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .foregroundStyle(isError ? palette.onErrorContainer : palette.onSurface)
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .background(isError ? palette.errorContainer : palette.surfaceContainerLow,
                    in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    // MARK: The phone

    private func load() async {
        answer = .asking
        do {
            guard let d = try await PhoneAppInspector.details(package: app.package) else {
                answer = .failed("The phone no longer lists this app. It may have been uninstalled.")
                return
            }
            answer = .known(d)
        } catch let error as PhoneAppActions.ActionError {
            answer = .failed(error.localizedDescription)
        } catch {
            answer = .failed("The phone didn't answer. Check the connection and try again.")
        }
    }

    private var questionTitle: String {
        switch question {
        case .forceStop: return "Force stop \(name)?"
        case .clearCache: return "Clear \(name)'s cache?"
        case nil: return ""
        }
    }

    private func run(_ asked: Question) {
        question = nil
        // Another phone may have taken over while the question stood there.
        guard !busy, env.pairing.pairedPeerId == target.peer else { return }
        busy = true
        note = nil
        let package = app.package
        Task {
            defer { busy = false }
            do {
                switch asked {
                case .forceStop:
                    try await PhoneAppInspector.forceStop(package: package)
                    note = ("Stopped \(name).", false)
                    await load()
                case .clearCache:
                    try await PhoneAppInspector.clearCache(package: package)
                    note = ("Cleared \(name)'s cache.", false)
                    cacheCleared = true
                }
            } catch {
                let what = asked == .forceStop ? "Couldn't stop \(name)" : "Couldn't clear \(name)'s cache"
                note = ("\(what): \(error.localizedDescription)", true)
            }
        }
    }
}

/// A small word on a capsule.
struct AppBadge: View {
    @Environment(\.pixelPalette) private var palette
    private let title: String
    private let isAccent: Bool

    init(_ title: String, isAccent: Bool = false) {
        self.title = title
        self.isAccent = isAccent
    }

    var body: some View {
        Text(title)
            .font(PixelTypography.labelSmall)
            .foregroundStyle(isAccent ? palette.primary : palette.onSurfaceVariant)
            .lineLimit(1)
            .padding(.horizontal, 9)
            .padding(.vertical, 4)
            .background(palette.surfaceContainerLowest, in: Capsule())
    }
}
