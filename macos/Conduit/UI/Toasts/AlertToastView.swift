import AppKit
import ConduitHelpers
import SwiftUI

/// One alert's card, as it stands. Memory only.
@MainActor
final class AlertToastModel: ObservableObject {
    @Published var item: NotificationItem
    @Published var icon: NSImage?
    /// The sender's, or whatever picture the app gave the alert. Never for a hidden one.
    @Published var picture: NSImage?
    @Published var isHovered = false
    @Published var isReplying = false
    @Published var reply = ""
    @Published var isBusy = false
    @Published var isCopied = false
    @Published var status: ToastStatus?

    init(item: NotificationItem) { self.item = item }

    var appName: String { item.appLabel.isEmpty ? item.package : item.appLabel }

    var plan: AlertToastPlan {
        AlertToastPlan(canReply: !item.redacted && item.actions.contains { $0.hasReply },
                       actions: item.redacted ? [] : item.actions.filter { !$0.hasReply }.map { ($0.index, $0.title) },
                       canOpen: !item.isTest)
    }
}

/// What the card's buttons do (`ToastPanel`).
@MainActor
protocol AlertToastActions: AnyObject {
    func hide()
    func open()
    func dismissOnPhone()
    func copyCode()
    func startReply()
    func endReply()
    func sendReply()
    func invoke(_ index: UInt8)
    /// The menu, under `button` in the card's own coordinates.
    func showMenu(under button: CGRect, hidden: [AlertToastPlan.Choice])
}

/// A phone alert: whose it is, what it says, and what its app offers. What every alert has (open, dismiss, more)
/// joins that row while the pointer is on the card. A click anywhere else opens it on the phone, as a tap there would.
struct AlertToastView: View {
    private static let space = "alert.toast"

    @ObservedObject var model: AlertToastModel
    weak var actions: AlertToastActions?
    @Environment(\.pixelPalette) private var palette
    @FocusState private var isTyping: Bool

    private static let clock: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .none
        f.timeStyle = .short
        return f
    }()

    private var item: NotificationItem { model.item }

    var body: some View {
        ToastCard(
            icon: icon,
            caption: model.appName,
            time: AlertToastPlan.time(postedMs: item.postTimeMs, now: Date(), format: Self.clock.string),
            title: item.redacted ? "Hidden for privacy" : item.title,
            text: item.redacted ? "This app's alerts show without their text here." : item.text,
            textLines: item.otp == nil ? 4 : 2,
            isHovered: model.isHovered,
            onClose: { actions?.hide() }
        ) {
            if let code = item.otp, !item.redacted { codeRow(code).padding(.top, 9) }
            if model.isReplying {
                replyField.padding(.top, 9)
            } else if !hidesButtons {
                buttons.padding(.top, 9)
            }
            if let status = model.status { ToastStatusLine(status: status).padding(.top, 8) }
        }
        .contentShape(Rectangle())
        .onTapGesture { if !model.isReplying, !item.isTest { actions?.open() } }
        .coordinateSpace(name: Self.space)
        // Without a pointer the row does not open.
        .accessibilityElement(children: .contain)
        .accessibilityAction(named: "Dismiss") { actions?.dismissOnPhone() }
        .accessibilityAction(named: "Open on phone") { if !item.isTest { actions?.open() } }
    }

    /// What the app offers stands there all the time.
    private var appOffers: Bool { model.plan.row != [.openOnPhone] && !model.plan.row.isEmpty }

    /// "Sent" stands alone for the moment before the card goes.
    private var hidesButtons: Bool {
        if case .done = model.status { return true }
        return !appOffers && !model.isHovered
    }

    private var icon: ToastIcon.Kind {
        if let picture = model.picture, !item.redacted { return .sender(picture, app: model.icon) }
        if let icon = model.icon { return .app(icon, isCovered: item.redacted) }
        if item.redacted { return .symbol("lock", .neutral) }
        return AlertToastPlan.initial(of: model.appName).map(ToastIcon.Kind.initial) ?? .symbol("notifications", .accent)
    }

    private func codeRow(_ code: String) -> some View {
        HStack(spacing: 8) {
            Text(code)
                .font(PixelTypography.numeric(23, weight: .semibold))
                .tracking(2.5)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .accessibilityLabel("Code \(code)")
            Spacer(minLength: 0)
            ToastButton(title: model.isCopied ? "Copied" : "Copy", icon: model.isCopied ? "check" : "content_copy", role: .primary) {
                actions?.copyCode()
            }
            .accessibilityLabel("Copy the code")
        }
        .padding(.leading, 14)
        .padding(.trailing, 7)
        .frame(height: 46)
        .background(palette.onSurface.opacity(0.07), in: RoundedRectangle(cornerRadius: 15, style: .continuous))
    }

    // MARK: Buttons

    private var buttons: some View {
        let row = model.plan.row
        return ViewThatFits(in: .horizontal) {
            ForEach((0...row.count).reversed(), id: \.self) { count in
                HStack(spacing: 6) {
                    ForEach(row.prefix(count), id: \.self, content: button)
                    HStack(spacing: 6) {
                        ToastButton(title: "Dismiss") { actions?.dismissOnPhone() }
                            .help("Take it away on the phone too")
                        if !item.isTest { more(hidden: Array(row.dropFirst(count))) }
                    }
                    // Their place is kept: the app's buttons must not move under the pointer.
                    .opacity(model.isHovered ? 1 : 0)
                    .animation(PixelMotion.fastEffects, value: model.isHovered)
                }
            }
        }
        .disabled(model.isBusy)
    }

    @ViewBuilder
    private func button(_ choice: AlertToastPlan.Choice) -> some View {
        switch choice {
        case .reply: ToastButton(title: "Reply", icon: "reply", role: item.otp == nil ? .primary : .tonal) { actions?.startReply() }
        case .app(let index, let title): ToastButton(title: title) { actions?.invoke(index) }
        case .openOnPhone: ToastButton(title: "Open on phone", icon: "open_in_new") { actions?.open() }
        }
    }

    private func more(hidden: [AlertToastPlan.Choice]) -> some View {
        GeometryReader { place in
            Button { actions?.showMenu(under: place.frame(in: .named(Self.space)), hidden: hidden) } label: {
                PixelIcon("more_horiz", size: 18)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .frame(width: 30, height: 30)
                    .background(palette.onSurface.opacity(0.10), in: Circle())
                    .contentShape(Circle())
            }
            .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
            .help("More")
            .accessibilityLabel("More about \(model.appName)")
        }
        .frame(width: 30, height: 30)
    }

    // MARK: Reply

    private var hasReply: Bool { !model.reply.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private var replyField: some View {
        HStack(spacing: 6) {
            TextField("Reply…", text: $model.reply)
                .textFieldStyle(.plain)
                .font(PixelFonts.uiFont(size: 13, weight: .regular))
                .foregroundStyle(palette.onSurface)
                .focused($isTyping)
                .onSubmit { actions?.sendReply() }
                .onExitCommand { actions?.endReply() }
                .accessibilityLabel("Reply to \(item.title.isEmpty ? model.appName : item.title)")
            Button { actions?.sendReply() } label: {
                PixelIcon("arrow_upward", size: 17, weight: .bold)
                    .foregroundStyle(hasReply ? palette.strong.text : palette.onSurfaceVariant)
                    .frame(width: 28, height: 28)
                    .background(hasReply ? palette.strong.color : palette.onSurface.opacity(0.10), in: Circle())
                    .contentShape(Circle())
            }
            .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
            .disabled(!hasReply || model.isBusy)
            .accessibilityLabel("Send reply")
        }
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .frame(height: 36)
        .background(palette.onSurface.opacity(0.07), in: RoundedRectangle(cornerRadius: 18, style: .circular))
        // Circular ends, around the round button.
        .overlay(RoundedRectangle(cornerRadius: 18, style: .circular).strokeBorder(palette.accent.opacity(isTyping ? 0.9 : 0.25), lineWidth: 1.5))
        .onAppear { isTyping = true }
    }
}
