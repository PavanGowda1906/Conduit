import AppKit
import Combine
import ConduitHelpers

/// Callbacks for toast buttons. Each returns `nil` on success or a short, content-free error.
@MainActor
protocol ToastActionHandler: AnyObject {
    func toastReply(key: String, text: String) async -> String?
    func toastInvoke(key: String, index: UInt8) async -> String?
    func toastDismissOnPhone(key: String) async -> String?
    func toastOpenOnPhone(_ item: NotificationItem) async -> String?
    func toastMute(package: String)
    /// The picture the alert carries, nil when it has none.
    func toastPicture(key: String) async -> NSImage?
}

/// Stacks the cards of the phone's alerts in the top-right corner of the main screen.
/// Panels never activate the app or steal focus unless the user clicks into the reply field.
@MainActor
final class FloatingToastController {
    weak var handler: ToastActionHandler?
    /// The icon of a phone app, once it is known, and the way to ask the phone for it (set by `AppEnvironment`).
    static var appIcon: (_ package: String) -> NSImage? = { _ in nil }
    static var fetchAppIcon: (_ package: String) async -> NSImage? = { _ in nil }

    private static let margin: CGFloat = 14
    private static let spacing: CGFloat = 10
    private static let maxVisible = 4

    /// Top to bottom.
    private var panels: [ToastPanel] = []
    private var themeCancellable: AnyCancellable?

    init() {
        // The cards follow the theme by themselves; light or dark is the window's.
        themeCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.panels.forEach { $0.appearance = PixelThemeStore.shared.nsAppearance }
            }
        }
    }

    func show(_ item: NotificationItem) {
        PixelFonts.registerIfNeeded()
        if let existing = panels.first(where: { $0.item.key == item.key }) {
            existing.update(item)
        } else {
            let panel = ToastPanel(item: item, controller: self)
            panels.insert(panel, at: 0)
            while panels.count > Self.maxVisible, let last = panels.last {
                close(last)
            }
            panel.alphaValue = 0
            layout(animated: false, only: panel)
            panel.orderFrontRegardless()
            // Native CASpringAnimation: drops in from just above its slot.
            PixelPanelMotion.springIn(panel, offset: CGVector(dx: 0, dy: 14), scale: 0.95)
        }
        layout(animated: true)
    }

    /// Removes the toast for `key` without touching the phone (e.g. it was cleared there).
    func dismiss(key: String) {
        guard let panel = panels.first(where: { $0.item.key == key }) else { return }
        panelDidFinish(panel)
    }

    func dismissAll() {
        panels.forEach { $0.orderOut(nil) }
        panels.removeAll()
    }

    fileprivate func panelDidFinish(_ panel: ToastPanel) {
        guard panels.contains(where: { $0 === panel }), !panel.isExiting else { return }
        panel.isExiting = true
        panel.stopTimer()
        // Springs right toward the screen edge, then the remaining toasts recoil upward.
        PixelPanelMotion.springOut(panel, offset: CGVector(dx: 24, dy: 0), scale: 0.96) { [weak self, weak panel] in
            guard let self, let panel else { return }
            self.close(panel)
            self.layout(animated: true)
        }
    }

    fileprivate func panelDidResize(_ panel: ToastPanel) {
        layout(animated: true)
    }

    private func close(_ panel: ToastPanel) {
        panel.stopTimer()
        panel.orderOut(nil)
        panels.removeAll { $0 === panel }
    }

    private func layout(animated: Bool, only: ToastPanel? = nil) {
        guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
        let visible = screen.visibleFrame
        var top = visible.maxY - Self.margin
        for panel in panels {
            let size = panel.cardSize
            let frame = NSRect(x: visible.maxX - Self.margin - size.width, y: top - size.height,
                               width: size.width, height: size.height)
            top = frame.minY - Self.spacing
            if let only, only !== panel { continue }
            if animated {
                panel.move(to: frame)
            } else {
                panel.setFrame(frame, display: true)
            }
        }
    }
}

// MARK: - Panel

/// One alert's card in its window. The shell (surface, hover pause, timer) is `ConduitToastPanel` (R-39), what
/// it looks like is `AlertToastView`; the controller owns the stack and the way out.
private final class ToastPanel: ConduitToastPanel, AlertToastActions {
    var item: NotificationItem { model.item }
    /// Set while the exit spring runs so repeated dismissals don't stack animations.
    var isExiting = false
    private weak var controller: FloatingToastController?
    private let model: AlertToastModel
    private var isMenuOpen = false

    init(item: NotificationItem, controller: FloatingToastController) {
        self.controller = controller
        model = AlertToastModel(item: item)
        super.init(contentRect: NSRect(x: 0, y: 0, width: ToastMetrics.width, height: 100))
        appearance = PixelThemeStore.shared.nsAppearance
        findIcon()
        findPicture()
        show(card: AlertToastView(model: model, actions: self))
        place = { [weak self] in
            guard let self else { return }
            self.controller?.panelDidResize(self)
        }
        restartTimer()
    }

    override var canBecomeKey: Bool { true }

    func update(_ item: NotificationItem) {
        let isSameCode = item.otp == model.item.otp
        model.item = item
        if !isSameCode { model.isCopied = false }
        findIcon()
        findPicture()
        fitCard()
        restartTimer()
    }

    private func findIcon() {
        let package = item.package
        model.icon = FloatingToastController.appIcon(package)
        guard model.icon == nil else { return }
        Task { [weak self] in
            guard let icon = await FloatingToastController.fetchAppIcon(package), let self, self.item.package == package else { return }
            self.model.icon = icon
        }
    }

    /// The next message of a group can be somebody else's.
    private func findPicture() {
        let item = item
        guard !item.redacted, !item.isTest else { return model.picture = nil }
        Task { [weak self] in
            let picture = await self?.controller?.handler?.toastPicture(key: item.key)
            guard let self, self.item == item else { return }
            self.model.picture = picture
        }
    }

    // MARK: Auto-dismiss (paused while hovered, replying or in the menu)

    override var canAutoDismiss: Bool { !model.isBusy && !model.isReplying && !isMenuOpen }

    override func hoverChanged(_ inside: Bool) {
        model.isHovered = inside
        super.hoverChanged(inside)
    }

    /// The default lifetime: longer for a code.
    private func restartTimer() {
        restartTimer(seconds: item.otp != nil ? 15 : 6)
    }

    /// The controller runs the exit spring and re-stacks the rest.
    override func autoDismissFired() { hide() }

    // MARK: Actions

    func hide() { controller?.panelDidFinish(self) }

    func copyCode() {
        guard let otp = item.otp else { return }
        let pb = NSPasteboard.general
        pb.clearContents()
        // Marks the value as secret so well-behaved clipboard managers skip it.
        let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
        pb.declareTypes([.string, concealed], owner: nil)
        pb.setString(otp, forType: .string)
        pb.setString("", forType: concealed)
        model.isCopied = true
        restartTimer(seconds: 2)
    }

    func startReply() {
        model.status = nil
        model.isReplying = true
        stopTimer()
        makeKey()
    }

    func endReply() {
        model.isReplying = false
        restartTimer(seconds: resumeAfterHover)
    }

    func sendReply() {
        let text = model.reply.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        run("Sending…") { handler, item in
            await handler.toastReply(key: item.key, text: text)
        } onSuccess: { [weak self] in
            self?.model.reply = ""
            self?.model.isReplying = false
            self?.finish(saying: "Sent")
        }
    }

    func invoke(_ index: UInt8) {
        run(nil) { handler, item in
            await handler.toastInvoke(key: item.key, index: index)
        } onSuccess: { [weak self] in self?.hide() }
    }

    func open() {
        run("Opening on phone…") { handler, item in
            await handler.toastOpenOnPhone(item)
        } onSuccess: { [weak self] in self?.finish(saying: "Open on the phone") }
    }

    func dismissOnPhone() {
        run(nil) { handler, item in
            await handler.toastDismissOnPhone(key: item.key)
        } onSuccess: { [weak self] in self?.hide() }
    }

    private func run(_ waiting: String?,
                     _ op: @escaping @MainActor (ToastActionHandler, NotificationItem) async -> String?,
                     onSuccess: @escaping @MainActor () -> Void) {
        guard let handler = controller?.handler, !model.isBusy else { return }
        model.isBusy = true
        stopTimer()
        model.status = waiting.map(ToastStatus.working)
        let item = self.item
        Task { [weak self] in
            let error = await op(handler, item)
            guard let self else { return }
            self.model.isBusy = false
            if let error {
                self.model.status = .problem(error)
                self.restartTimer(seconds: 5)
            } else {
                onSuccess()
            }
        }
    }

    /// Says how it went for a moment, then goes.
    private func finish(saying text: String) {
        model.status = .done(text)
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 900_000_000)
            self?.hide()
        }
    }

    // MARK: Menu

    func showMenu(under button: CGRect, hidden: [AlertToastPlan.Choice]) {
        let menu = NSMenu()
        for choice in hidden {
            switch choice {
            case .reply: menu.addItem(CardMenuItem("Reply") { [weak self] in self?.startReply() })
            case .app(let index, let title): menu.addItem(CardMenuItem(title) { [weak self] in self?.invoke(index) })
            case .openOnPhone: break
            }
        }
        if model.plan.opensFromMenu || hidden.contains(.openOnPhone) {
            menu.addItem(CardMenuItem("Open on phone") { [weak self] in self?.open() })
        }
        let package = item.package
        if AndroidName.isValidPackage(package) {
            menu.addItem(.separator())
            menu.addItem(CardMenuItem("No floating alerts from \(model.appName)") { [weak self] in
                self?.controller?.handler?.toastMute(package: package)
                self?.hide()
            })
        }
        isMenuOpen = true
        stopTimer()
        // Comes back once the menu is closed. The card's coordinates start at its top.
        menu.popUp(positioning: nil, at: NSPoint(x: button.minX, y: content.bounds.height - button.maxY - 6), in: content)
        isMenuOpen = false
        restartTimer(seconds: resumeAfterHover)
    }
}

private final class CardMenuItem: NSMenuItem {
    private let run: () -> Void

    init(_ title: String, run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(chosen), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    @objc private func chosen() { run() }
}
