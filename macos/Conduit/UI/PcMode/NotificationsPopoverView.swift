import AppKit
import SwiftUI

/// One notification card. Built from `NotificationStore.active` and held in memory only; a
/// redacted notification never carries its content here.
struct NotificationCardEntry: Identifiable, Equatable {
    let key: String
    let appLabel: String
    let icon: NSImage?
    let title: String
    let text: String
    let redacted: Bool
    let isOngoing: Bool
    /// The notification has a reply action (messaging apps).
    let canReply: Bool
    let postTimeMs: Int64
    let package: String
    /// The notification's own buttons, without the one that takes a reply.
    let buttons: [CardButton]
    /// It holds a one-time code, which Copy Code puts on the clipboard. The code itself is not here.
    let hasCode: Bool

    struct CardButton: Equatable {
        let index: UInt8
        let title: String
    }

    var id: String { key }

    static let redactedTitle = "Hidden for privacy"
    static let redactedText = "This app's alerts show without their text here."

    /// Same wording as the floating toast: a redacted notification shows only the privacy note.
    init(item: NotificationItem, icon: NSImage?) {
        key = item.key
        appLabel = item.appLabel.isEmpty ? item.package : item.appLabel
        self.icon = icon
        redacted = item.redacted
        title = item.redacted ? Self.redactedTitle : item.title
        text = item.redacted ? Self.redactedText : item.text
        isOngoing = item.isOngoing
        canReply = item.actions.contains { $0.hasReply }
        postTimeMs = item.postTimeMs
        package = item.package
        buttons = item.redacted ? [] : item.actions.filter { !$0.hasReply && !$0.title.isEmpty }.prefix(3)
            .map { CardButton(index: $0.index, title: String($0.title.prefix(18))) }
        hasCode = item.otp != nil && !item.redacted
    }

    static func == (a: NotificationCardEntry, b: NotificationCardEntry) -> Bool {
        a.key == b.key && a.appLabel == b.appLabel && a.icon === b.icon && a.title == b.title && a.text == b.text
            && a.redacted == b.redacted && a.isOngoing == b.isOngoing && a.canReply == b.canReply
            && a.postTimeMs == b.postTimeMs && a.package == b.package && a.buttons == b.buttons && a.hasCode == b.hasCode
    }
}

/// What the notification cards do. Implemented by `PcModeTrayController`.
@MainActor
protocol NotificationsPopoverActions: AnyObject {
    func replyToNotification(key: String, text: String)
    func dismissNotification(key: String)
    /// Its app, in PC Mode.
    func openNotification(package: String)
    func pressNotificationButton(key: String, index: UInt8)
    func copyNotificationCode(key: String)
    func clearNotifications()
    func undoClearNotifications()
}

/// State the notifications popover renders. Memory only: nothing here is logged or persisted, and
/// the reply draft is cleared after a successful send and whenever the popover closes.
@MainActor
final class NotificationsPopoverModel: ObservableObject {
    /// Newest first.
    @Published var cards: [NotificationCardEntry] = []
    /// The listener status line while notification access is off or not connected on the phone.
    @Published var listenerNote: String?
    /// The card whose reply field is open.
    @Published var replyingKey: String?
    @Published var replyText = ""
    @Published var busyKeys: Set<String> = []
    @Published var isClearing = false
    /// Why "Clear all" did not clear all.
    @Published var clearError: String?
    /// Short, content-free errors per card.
    @Published var errors: [String: String] = [:]
    /// Bumped when a reply field opens, so it takes focus.
    @Published var replyFocusRequest = 0

    weak var actions: NotificationsPopoverActions?

    func set<Value: Equatable>(_ keyPath: ReferenceWritableKeyPath<NotificationsPopoverModel, Value>, _ value: Value) {
        if self[keyPath: keyPath] != value { self[keyPath: keyPath] = value }
    }

    func startReply(_ key: String) {
        if replyingKey != key {
            replyingKey = key
            replyText = ""
        }
        errors[key] = nil
        replyFocusRequest += 1
    }

    func cancelReply() {
        set(\.replyingKey, nil)
        set(\.replyText, "")
    }

    /// Drops drafts, errors and busy marks (the popover closed or PC Mode ended).
    func resetTransientState() {
        cancelReply()
        set(\.errors, [:])
        set(\.clearError, nil)
        set(\.busyKeys, [])
    }
}

/// The notifications popover above the taskbar bell: the phone's active notifications, newest
/// first, with inline Reply (when the app offers it) and Dismiss. Stitch styling on the panel's
/// single NSVisualEffectView: #18181B surface, 1 px #2F2F35 border, radius 24. Observes only
/// `NotificationsPopoverModel`.
struct NotificationsPopoverView: View {
    @ObservedObject var model: NotificationsPopoverModel
    @FocusState private var replyFocused: Bool
    @State private var listHeight: CGFloat = 0

    static let width: CGFloat = 360
    /// The card list scrolls beyond this, keeping the popover within about 480 pt.
    static let maxListHeight: CGFloat = 400

    var body: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceMD) {
            header
            if let note = model.listenerNote {
                HStack(spacing: PcModeStyle.spaceSM) {
                    PixelIcon("notifications_off", size: 16)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                    Text(note)
                        .font(PcModeStyle.labelMd)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, PcModeStyle.spaceMD)
                .padding(.vertical, PcModeStyle.spaceSM)
                .background(RoundedRectangle(cornerRadius: PcModeStyle.radiusMD, style: .continuous)
                    .fill(PcModeStyle.containerHigh))
            }
            if model.cards.isEmpty {
                VStack(spacing: PcModeStyle.spaceSM) {
                    PixelIcon("notifications", size: 24)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                    Text("No notifications")
                        .font(PcModeStyle.titleSm)
                        .foregroundColor(PcModeStyle.onSurface)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, PcModeStyle.spaceXL)
            } else {
                ScrollView(.vertical, showsIndicators: false) {
                    VStack(spacing: PcModeStyle.spaceSM) {
                        ForEach(model.cards) { card in
                            NotificationCardView(card: card, model: model, replyFocused: $replyFocused)
                        }
                    }
                    .background(GeometryReader { proxy in
                        Color.clear.preference(key: NotificationListHeightKey.self, value: proxy.size.height)
                    })
                }
                .frame(height: min(max(listHeight, 1), Self.maxListHeight))
                .onPreferenceChange(NotificationListHeightKey.self) { height in
                    if height != listHeight { listHeight = height }
                }
            }
        }
        .padding(PcModeStyle.spaceLG)
        .frame(width: Self.width)
        .background(PcModeStyle.container.opacity(0.95))
        .clipShape(RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous)
                .strokeBorder(PcModeStyle.outline, lineWidth: 1)
        )
        .environment(\.colorScheme, .dark)
        .onChange(of: model.replyFocusRequest) { _ in
            replyFocused = true
            // The field appears in this update; focus it once it exists.
            Task { @MainActor in replyFocused = true }
        }
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: PcModeStyle.spaceSM) {
            Text("Notifications")
                .font(PcModeStyle.titleMd)
                .foregroundColor(PcModeStyle.onSurface)
            if !model.cards.isEmpty {
                Text("\(model.cards.count)")
                    .font(PcModeStyle.monoSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
            }
            Spacer(minLength: 0)
            if let error = model.clearError {
                Text(error)
                    .font(PcModeStyle.labelSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .lineLimit(1)
            }
            if model.isClearing || model.cards.contains(where: { !$0.isOngoing }) {
                Button {
                    if model.isClearing { model.actions?.undoClearNotifications() } else { model.actions?.clearNotifications() }
                } label: {
                    Text(model.isClearing ? "Undo" : "Clear all")
                        .font(PcModeStyle.labelMd)
                        .foregroundColor(PcModeStyle.onSurface)
                        .padding(.horizontal, PcModeStyle.spaceMD)
                        .frame(height: 28)
                }
                .buttonStyle(PcModeFlatButtonStyle())
                .help(model.isClearing ? "Brings them back" : "Dismisses every notification on the phone")
            }
        }
    }
}

private struct NotificationListHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0

    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// One card: app, title and text, then Reply / Dismiss. Reply opens an inline field with Send.
private struct NotificationCardView: View {
    let card: NotificationCardEntry
    @ObservedObject var model: NotificationsPopoverModel
    var replyFocused: FocusState<Bool>.Binding

    private var isBusy: Bool { model.busyKeys.contains(card.key) }
    private var isReplying: Bool { model.replyingKey == card.key }

    var body: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceSM) {
            Button { model.actions?.openNotification(package: card.package) } label: { content }
                .buttonStyle(.plain)
                .help("Open \(card.appLabel)")
                .accessibilityHint("Opens the app")
            if isReplying {
                replyField
            }
            actionRow
        }
        .padding(PcModeStyle.spaceMD)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
            .fill(PcModeStyle.containerHigh.opacity(0.7)))
        .overlay(RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
            .strokeBorder(PcModeStyle.outline, lineWidth: 1))
        .animation(PixelMotion.defaultEffects, value: isReplying)
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceSM) {
            HStack(spacing: PcModeStyle.spaceSM) {
                TaskbarAppIcon(icon: card.icon, size: 16)
                Text(card.appLabel)
                    .font(PcModeStyle.labelSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Text(Self.time(card.postTimeMs))
                    .font(PcModeStyle.monoSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
            }
            if !card.title.isEmpty {
                Text(card.title)
                    .font(PcModeStyle.titleSm)
                    .foregroundColor(card.redacted ? PcModeStyle.onSurfaceVariant : PcModeStyle.onSurface)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !card.text.isEmpty {
                Text(card.text)
                    .font(PcModeStyle.bodyMd)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .lineLimit(4)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
    }

    private var replyField: some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            TextField("Reply…", text: $model.replyText,
                      prompt: Text("Reply…").foregroundColor(PcModeStyle.onSurfaceVariant))
                .textFieldStyle(.plain)
                .font(PcModeStyle.bodyMd)
                .foregroundColor(PcModeStyle.onSurface)
                .focused(replyFocused)
                .disabled(isBusy)
                .onSubmit(send)
                .accessibilityLabel("Reply to \(card.appLabel)")
            Button(action: send) {
                PixelIcon("send", size: 14, isFilled: true)
                    .foregroundColor(PcModeStyle.onActive)
                    .frame(width: 28, height: 28)
            }
            .buttonStyle(PcModeFlatButtonStyle(resting: PcModeStyle.active, showsHover: false))
            .disabled(isBusy || model.replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .help("Send")
            .accessibilityLabel("Send reply")
        }
        .padding(.leading, PcModeStyle.spaceMD)
        .padding(.trailing, PcModeStyle.spaceXS)
        .frame(height: 36)
        .background(Capsule().fill(PcModeStyle.container))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
    }

    /// The notification's own buttons can be long, so they may take a second line.
    private var actionRow: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceSM) {
            if !card.buttons.isEmpty {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: PcModeStyle.spaceSM) { ownButtons }
                    VStack(alignment: .leading, spacing: PcModeStyle.spaceSM) { ownButtons }
                }
            }
            mainButtons
        }
    }

    @ViewBuilder private var ownButtons: some View {
        ForEach(card.buttons, id: \.index) { button in
            pill(button.title) { model.actions?.pressNotificationButton(key: card.key, index: button.index) }
        }
    }

    private var mainButtons: some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            if card.hasCode {
                pill("Copy code") { model.actions?.copyNotificationCode(key: card.key) }
            }
            if card.canReply {
                if isReplying {
                    pill("Cancel") { model.cancelReply() }
                } else {
                    pill("Reply") { model.startReply(card.key) }
                }
            }
            if !card.isOngoing {
                pill("Dismiss") { model.actions?.dismissNotification(key: card.key) }
            }
            if isBusy {
                ProgressView()
                    .controlSize(.small)
                    .frame(width: 16, height: 16)
            }
            if let error = model.errors[card.key] {
                Text(error)
                    .font(PcModeStyle.labelSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .lineLimit(2)
            }
            Spacer(minLength: 0)
        }
    }

    private func pill(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(PcModeStyle.labelMd)
                .foregroundColor(PcModeStyle.onSurface)
                .padding(.horizontal, PcModeStyle.spaceMD)
                .frame(height: 28)
        }
        .buttonStyle(PcModeFlatButtonStyle(resting: PcModeStyle.container))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1).allowsHitTesting(false))
        .disabled(isBusy)
    }

    private func send() {
        let text = model.replyText
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        model.actions?.replyToNotification(key: card.key, text: text)
    }

    private static func time(_ postTimeMs: Int64) -> String {
        Date(timeIntervalSince1970: TimeInterval(postTimeMs) / 1000).formatted(date: .omitted, time: .shortened)
    }
}
