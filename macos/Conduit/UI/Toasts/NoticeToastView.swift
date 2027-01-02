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
        case "error": return .bad
        default: return .accent
        }
    }
}

/// Something the phone or Conduit has to say: a shared link, the way back to a phone.
struct NoticeToastView: View {
    @ObservedObject var model: NoticeToastModel
    let onClose: () -> Void

    var body: some View {
        ToastCard(icon: .symbol(model.icon, model.tone), title: model.title, text: model.detail, textLines: 3,
                  isHovered: model.isHovered, onClose: onClose) {
            if !model.buttons.isEmpty { row.padding(.top, 9) }
            if model.isBusy { ProgressView().progressViewStyle(.linear).padding(.top, 9) }
            if let status = model.status { ToastStatusLine(status: status).padding(.top, 8) }
        }
    }

    private var row: some View {
        HStack(spacing: 6) {
            ForEach(Array(model.buttons.enumerated()), id: \.offset) { _, button in
                ToastButton(title: button.title, role: button.role, action: button.handler)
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
        }
    }
}
