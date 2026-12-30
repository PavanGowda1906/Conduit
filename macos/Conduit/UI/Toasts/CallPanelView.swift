import ConduitHelpers
import SwiftUI

/// What the call panel shows. Memory only: the caller's name is in it.
@MainActor
final class CallPanelModel: ObservableObject {
    @Published var popup: CallPopup
    @Published var buttons: CallButtons?
    @Published var started = Date()
    /// Answering or ending is on its way.
    @Published var isBusy = false
    @Published var status: ToastStatus?
    @Published var isHovered = false

    init(_ popup: CallPopup) { self.popup = popup }
}

/// A call, from the first ring to the end: who it is, and everything the phone lets this Mac do with it.
struct CallPanelView: View {
    struct Actions {
        let answer, end, allowMore, close: () -> Void
        let run: (CallCommand) -> Void
    }

    @ObservedObject var model: CallPanelModel
    let actions: Actions

    var body: some View {
        let popup = model.popup
        VStack(spacing: 0) {
            ToastCard(icon: .symbol(popup.isTalking ? "phone_in_talk" : "call", .good), title: popup.title,
                      text: popup.isTalking ? "" : popup.detail, textLines: 3, isHovered: model.isHovered, onClose: actions.close) {
                if popup.isTalking { CallTimeLine(started: model.started, buttons: model.buttons, detail: popup.detail) }
            }
            VStack(alignment: .leading, spacing: 8) {
                if popup.isTalking, let buttons = model.buttons {
                    CallButtonRow(buttons: buttons, run: actions.run, allowMore: actions.allowMore)
                }
                if popup.canControl {
                    HStack(spacing: 8) {
                        ToastButton(title: popup.isTalking ? "End" : "Decline", icon: "call_end", role: .bad, fillsWidth: true, action: actions.end)
                        if !popup.isTalking {
                            ToastButton(title: "Answer", icon: "call", role: .good, fillsWidth: true, action: actions.answer)
                        }
                    }
                    .disabled(model.isBusy)
                }
                if let status = model.status { ToastStatusLine(status: status) }
            }
            .padding([.horizontal, .bottom], ToastMetrics.padding)
        }
        // Long words wrap instead of widening it.
        .frame(width: ToastMetrics.width)
    }
}

/// The running clock, and how the call stands.
struct CallTimeLine: View {
    @Environment(\.pixelPalette) private var palette
    let started: Date
    let buttons: CallButtons?
    let detail: String

    var body: some View {
        TimelineView(.periodic(from: started, by: 1)) { time in
            Text(CallClock.line(since: started, now: time.date, buttons: buttons, phone: detail))
                .font(PixelFonts.uiFont(size: 13, weight: .regular).monospacedDigit())
                .foregroundStyle(palette.onSurfaceVariant)
                .lineLimit(2)
        }
    }
}

/// Mute, keypad, speaker and hold: the panel and Home share them.
struct CallButtonRow: View {
    let buttons: CallButtons
    let run: (CallCommand) -> Void
    let allowMore: () -> Void
    @Environment(\.pixelPalette) private var palette
    @State private var showsKeypad = false
    @State private var asks = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                if buttons.canMute {
                    CallTile(title: "Mute", icon: buttons.isMuted ? "mic_off" : "mic", isOn: buttons.isMuted) { run(.mute(on: !buttons.isMuted)) }
                }
                if buttons.canKeypad {
                    CallTile(title: "Keypad", icon: "dialpad", isOn: showsKeypad) { showsKeypad.toggle() }
                }
                place
                if buttons.canHold {
                    CallTile(title: "Hold", icon: buttons.isOnHold ? "play_arrow" : "pause", isOn: buttons.isOnHold) { run(.hold(on: !buttons.isOnHold)) }
                }
                if buttons.hasMore {
                    CallTile(title: "More", icon: "more_horiz", isOn: asks) { asks.toggle() }
                        .accessibilityLabel(CallHandover.title)
                }
            }
            // First what it means, then the click that allows it.
            if asks, buttons.hasMore {
                Text(CallHandover.question)
                    .font(PixelFonts.uiFont(size: 13, weight: .regular))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    ToastButton(title: "Allow", role: .primary) {
                        asks = false
                        allowMore()
                    }
                    ToastButton(title: "Not now") { asks = false }
                }
            }
            if showsKeypad, buttons.canKeypad {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3), spacing: 6) {
                    ForEach(CallButtons.keys, id: \.self) { key in CallTile(title: key, icon: nil, isOn: false) { run(.key(key: key)) } }
                }
                .transition(.opacity)
            }
        }
        .animation(PixelMotion.fastEffects, value: showsKeypad)
        .animation(PixelMotion.fastEffects, value: asks)
    }

    @ViewBuilder private var place: some View {
        if let next = buttons.speakerSwitchesTo {
            CallTile(title: "Speaker", icon: "volume_up", isOn: buttons.place == .speaker) { run(.route(to: next.route)) }
        } else if !buttons.places.isEmpty {
            Menu {
                ForEach(buttons.places, id: \.self) { to in
                    Toggle(to.title, isOn: Binding(get: { buttons.place == to }, set: { if $0 { run(.route(to: to.route)) } }))
                }
            } label: {
                CallTile.Face(title: buttons.place?.title ?? "Sound", icon: buttons.place?.icon ?? "volume_up", isOn: false, isHovered: false)
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .help("Where the call is heard")
        }
    }
}

struct CallTile: View {
    let title: String
    let icon: String?
    let isOn: Bool
    let action: () -> Void
    @State private var isHovered = false

    var body: some View {
        Button(action: action) { Face(title: title, icon: icon, isOn: isOn, isHovered: isHovered) }
            .buttonStyle(PixelTactileButtonStyle(focusShape: .rounded(14)))
            .onHover { isHovered = $0 }
            .animation(PixelMotion.fastEffects, value: isHovered)
            .accessibilityLabel(title)
            .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    struct Face: View {
        @Environment(\.pixelPalette) private var palette
        let title: String
        let icon: String?
        let isOn: Bool
        let isHovered: Bool

        var body: some View {
            VStack(spacing: 3) {
                if let icon { PixelIcon(icon, size: 19, isFilled: true) }
                Text(title)
                    .font(PixelFonts.uiFont(size: icon == nil ? 16 : 11.5, weight: .semibold))
                    .lineLimit(1)
            }
            .foregroundStyle(isOn ? palette.strong.text : palette.onSurface)
            .frame(maxWidth: .infinity)
            .frame(height: icon == nil ? 34 : 50)
            .background(isOn ? palette.strong.color : palette.onSurface.opacity(isHovered ? 0.17 : 0.10),
                        in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
    }
}

extension CallButtons {
    init(_ c: CallControlsInfo) {
        self.init(canMute: c.canMute, canHold: c.canHold, canKeypad: c.canKeypad, isMuted: c.isMuted, isOnHold: c.isOnHold,
                  place: c.route.map(Place.init), places: c.canRoute ? c.routes.map(Place.init) : [], hasMore: c.needsAllowing)
    }
}

extension CallButtons.Place {
    init(_ route: CallRoute) {
        switch route {
        case .earpiece: self = .earpiece
        case .bluetooth: self = .bluetooth
        case .headset: self = .headset
        case .speaker: self = .speaker
        }
    }

    var route: CallRoute {
        switch self {
        case .earpiece: return .earpiece
        case .bluetooth: return .bluetooth
        case .headset: return .headset
        case .speaker: return .speaker
        }
    }
}
