import SwiftUI

/// A notice's card, as it stands. Memory only.
@MainActor
final class NoticeToastModel: ObservableObject {
    @Published var icon: String
    @Published var title: String
    @Published var detail: String
    @Published var buttons: [HandoffToastPanel.Button] = []
    @Published var isBusy = false
    @Published var status: ToastStatus?
    @Published var isHovered = false

    init(icon: String, title: String, detail: String) {
        self.icon = icon
        self.title = title
        self.detail = detail
    }

    var tone: ToastIcon.Tone {
        switch icon {
        case "call": return .good
        case "error": return .bad
        default: return .accent
        }
    }
}

/// Something the phone or Conduit has to say: a shared link, a call, the way back to a phone.
struct NoticeToastView: View {
    @ObservedObject var model: NoticeToastModel
    let onClose: () -> Void

    /// Answer and Decline share the whole width: they are pressed in a hurry.
    private var isCall: Bool { model.buttons.contains { $0.style == .answer } }

    var body: some View {
        VStack(spacing: 0) {
            card
            if isCall {
                VStack(alignment: .leading, spacing: 8) {
                    row
                    if let status = model.status { ToastStatusLine(status: status) }
                }
                .padding([.horizontal, .bottom], ToastMetrics.padding)
            }
        }
    }

    private var card: some View {
        ToastCard(icon: .symbol(model.icon, model.tone), title: model.title, text: model.detail, textLines: 3,
                  isHovered: model.isHovered, onClose: onClose) {
            if !model.buttons.isEmpty, !isCall { row.padding(.top, 9) }
            if model.isBusy, !isCall { ProgressView().progressViewStyle(.linear).padding(.top, 9) }
            if let status = model.status, !isCall { ToastStatusLine(status: status).padding(.top, 8) }
        }
    }

    private var row: some View {
        HStack(spacing: isCall ? 8 : 6) {
            ForEach(Array(model.buttons.enumerated()), id: \.offset) { _, button in
                ToastButton(title: button.title, icon: button.icon, role: button.role, fillsWidth: isCall, action: button.handler)
            }
        }
        .disabled(model.isBusy)
    }
}

private extension HandoffToastPanel.Button {
    var role: ToastButton.Role {
        switch style {
        case .primary: return .primary
        case .tonal: return .tonal
        case .answer: return .good
        case .decline: return .bad
        }
    }

    var icon: String? {
        switch style {
        case .answer: return "call"
        case .decline: return "call_end"
        case .primary, .tonal: return nil
        }
    }
}
