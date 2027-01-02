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
/// While talking, End stays where it is whatever opens below, also when the panel is only a bar.
struct CallPanelView: View {
    struct Actions {
        let answer, end, allowMore, close: () -> Void
        let run: (CallCommand) -> Void
    }

    @ObservedObject var model: CallPanelModel
    @ObservedObject var here: CallSoundController
    let actions: Actions
    @AppStorage(DefaultsKey.callPanelSmall.rawValue) private var isSmall = false

    var body: some View {
        VStack(spacing: 0) {
            if model.popup.isTalking { talking } else { ringing }
        }
        // Long words wrap instead of widening it.
        .frame(width: ToastMetrics.width)
        .animation(PixelMotion.fastEffects, value: isSmall)
    }

    @ViewBuilder private var ringing: some View {
        let popup = model.popup
        ToastCard(icon: .symbol("call", .good), title: popup.title, text: popup.detail, textLines: 3, isHovered: model.isHovered,
                  onClose: here.sound.isActive ? nil : actions.close) {}
        if popup.canControl || model.status != nil {
            VStack(alignment: .leading, spacing: 10) {
                if popup.canControl {
                    HStack(spacing: 8) {
                        ToastButton(title: "Decline", icon: "call_end", role: .bad, fillsWidth: true, action: actions.end)
                        ToastButton(title: "Answer", icon: "call", role: .good, fillsWidth: true, action: actions.answer)
                    }
                    .disabled(model.isBusy)
                }
                if let status = model.status { ToastStatusLine(status: status) }
            }
            .padding([.horizontal, .bottom], ToastMetrics.padding)
        }
    }

    @ViewBuilder private var talking: some View {
        let popup = model.popup
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: ToastMetrics.gap) {
                ToastIcon(kind: CallPopup.initials(of: popup.caller).map { .initial($0) } ?? .symbol("phone_in_talk", .good))
                VStack(alignment: .leading, spacing: 2) {
                    CallTitle(title: popup.title, font: PixelFonts.uiFont(size: 14.5, weight: .semibold), sound: here.sound)
                    CallTimeLine(started: model.started, buttons: model.buttons, detail: popup.detail, ends: popup.canControl, sound: here.sound)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 8) {
                    if isSmall, let buttons = here.sound.buttons(model.buttons), buttons.canMute {
                        CallRoundButton(title: buttons.isMuted ? "Unmute" : "Mute", icon: buttons.isMuted ? "mic_off" : "mic",
                                        look: buttons.isMuted ? .on : .plain) { here.runs(actions.run)(.mute(on: !buttons.isMuted)) }
                    }
                    if popup.canControl {
                        CallRoundButton(title: "End", icon: "call_end", look: .end, action: actions.end).disabled(model.isBusy)
                    }
                    HStack(spacing: 0) {
                        ToastCloseButton(icon: isSmall ? "expand_more" : "expand_less", label: isSmall ? "Show all buttons" : "Make this small",
                                         isHovered: model.isHovered) { isSmall.toggle() }
                        if !isSmall, !here.sound.isActive { ToastCloseButton(isHovered: model.isHovered, action: actions.close) }
                    }
                }
            }
            if !isSmall {
                CallControls(buttons: model.buttons, here: here, run: actions.run, allowMore: actions.allowMore)
            }
            CallStatusLines(own: model.status, here: here)
        }
        .padding(ToastMetrics.padding)
    }
}

/// Who it is, and beside that whether the call is being recorded: nobody may overlook it.
struct CallTitle: View {
    @Environment(\.pixelPalette) private var palette
    let title: String
    let font: Font
    let sound: CallSound

    var body: some View {
        HStack(spacing: 8) {
            Text(title)
                .font(font)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
            if let since = sound.recordingSince {
                TimelineView(.periodic(from: since, by: 1)) { time in
                    let clock = sound.recorded(now: time.date) ?? ""
                    HStack(spacing: 4) {
                        PixelIcon("fiber_manual_record", size: 11, isFilled: true)
                        Text(clock).font(PixelFonts.uiFont(size: 11.5, weight: .semibold).monospacedDigit())
                    }
                    .foregroundStyle(.white)
                    .padding(.leading, 6)
                    .padding(.trailing, 8)
                    .frame(height: 20)
                    .background(ToastButton.bad, in: Capsule())
                    .fixedSize()
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Recording, \(clock)")
                }
                .help("This call is being recorded")
            }
        }
    }
}

/// The running clock, and how the call stands.
struct CallTimeLine: View {
    @Environment(\.pixelPalette) private var palette
    let started: Date
    let buttons: CallButtons?
    let detail: String
    let ends: Bool
    let sound: CallSound

    var body: some View {
        TimelineView(.periodic(from: started, by: 1)) { time in
            Text(CallClock.line(since: started, now: time.date, buttons: sound.buttons(buttons), phone: detail, isOnMac: sound.place == .mac, ends: ends))
                .font(PixelFonts.uiFont(size: 13, weight: .regular).monospacedDigit())
                .foregroundStyle(palette.onSurfaceVariant)
                .lineLimit(2)
        }
    }
}

/// What came of the last click, and what the call's sound has to say. Always the last thing.
struct CallStatusLines: View {
    let own: ToastStatus?
    @ObservedObject var here: CallSoundController

    var body: some View {
        if let own { ToastStatusLine(status: own) }
        if let status = here.status, status != own { ToastStatusLine(status: status) }
    }
}

/// Everything one can do with a running call; the panel and Home share it. What a button opens stands below all
/// buttons, one thing at a time, so that none of them moves.
struct CallControls: View {
    private enum Pane { case keypad, devices, recording, more }

    let buttons: CallButtons?
    @ObservedObject var here: CallSoundController
    /// Home has room for all in one row.
    var isWide = false
    let run: (CallCommand) -> Void
    let allowMore: () -> Void
    @AppStorage(DefaultsKey.callRecordingKnown.rawValue) private var isKnown = false
    @Environment(\.pixelPalette) private var palette
    @State private var open: Pane?

    var body: some View {
        let sound = here.sound, buttons = sound.buttons(buttons)
        let hasTiles = buttons.map { $0.canMute || $0.canKeypad || $0.canHold || $0.hasMore || !$0.places.isEmpty } ?? false
        let hasSound = sound.canTalk || sound.canRecord || sound.isActive
        if hasTiles || hasSound {
            VStack(alignment: .leading, spacing: 8) {
                if isWide {
                    HStack(spacing: 8) {
                        if hasTiles, let buttons { tiles(buttons) }
                        if hasSound { soundTiles }
                    }
                } else {
                    if hasTiles, let buttons { HStack(spacing: 8) { tiles(buttons) } }
                    if hasSound { HStack(spacing: 8) { soundTiles } }
                }
                if let pane = shown(buttons) {
                    content(of: pane)
                        .frame(maxWidth: isWide ? 420 : .infinity, alignment: .leading)
                        .padding(.top, 4)
                        .transition(.opacity)
                }
            }
            .animation(PixelMotion.fastEffects, value: open)
            .animation(PixelMotion.fastEffects, value: sound)
        }
    }

    /// What is open, as long as it still makes sense.
    private func shown(_ buttons: CallButtons?) -> Pane? {
        let sound = here.sound
        switch open {
        case .keypad: return buttons?.canKeypad == true ? .keypad : nil
        case .devices: return sound.place != .phone ? .devices : nil
        case .recording: return sound.canRecord && !sound.isRecording ? .recording : nil
        case .more: return buttons?.hasMore == true ? .more : nil
        case nil: return nil
        }
    }

    private func toggle(_ pane: Pane) { open = open == pane ? nil : pane }

    @ViewBuilder private func tiles(_ buttons: CallButtons) -> some View {
        let run = here.runs(run)
        if buttons.canMute {
            CallTile(title: "Mute", icon: buttons.isMuted ? "mic_off" : "mic", isOn: buttons.isMuted) { run(.mute(on: !buttons.isMuted)) }
        }
        if buttons.canKeypad {
            CallTile(title: "Keypad", icon: "dialpad", isOn: open == .keypad) { toggle(.keypad) }
        }
        if here.sound.place != .phone {
            CallTile(title: "Sound", icon: "volume_up", isOn: open == .devices) { toggle(.devices) }
                .help("Which microphone and speaker of this Mac the call uses")
        } else {
            place(buttons)
        }
        if buttons.canHold {
            CallTile(title: "Hold", icon: buttons.isOnHold ? "play_arrow" : "pause", isOn: buttons.isOnHold) { run(.hold(on: !buttons.isOnHold)) }
        }
        if buttons.hasMore {
            CallTile(title: "More", icon: "more_horiz", isOn: open == .more) { toggle(.more) }
                .accessibilityLabel(CallHandover.title)
        }
    }

    @ViewBuilder private func place(_ buttons: CallButtons) -> some View {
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

    @ViewBuilder private var soundTiles: some View {
        let sound = here.sound, height: CGFloat = isWide ? 50 : 42
        if sound.place != .phone {
            WideCallTile(title: "Back to phone", icon: "smartphone", height: height) { here.talkOnPhone() }
        } else if sound.canTalk {
            WideCallTile(title: "Talk on this Mac", icon: "laptop_mac", height: height) { here.talkHere() }
                .help("The Mac's microphone and speakers instead of the phone's")
        }
        if sound.isRecording {
            WideCallTile(title: "Stop recording", icon: "stop_circle", isRecording: true, height: height) { here.stopRecording() }
        } else if sound.canRecord {
            WideCallTile(title: "Record", icon: "fiber_manual_record", height: height) { if isKnown { here.record() } else { toggle(.recording) } }
                .help("Both sides, to a file in \(here.folderName)")
        }
    }

    @ViewBuilder private func content(of pane: Pane) -> some View {
        switch pane {
        case .keypad:
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3), spacing: 6) {
                ForEach(CallButtons.keys, id: \.self) { key in CallTile(title: key, icon: nil, isOn: false) { run(.key(key: key)) } }
            }
        case .devices:
            CallDeviceMenus(devices: here.devices)
        // First what it means, then the click that does it.
        case .recording:
            question(CallSound.question(folder: here.folderName), yes: "Record this call") {
                isKnown = true
                here.record()
            }
        case .more:
            question(CallHandover.question, yes: "Allow", action: allowMore)
        }
    }

    private func question(_ text: String, yes: String, action: @escaping () -> Void) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(text)
                .font(PixelFonts.uiFont(size: 13, weight: .regular))
                .foregroundStyle(palette.onSurfaceVariant)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                ToastButton(title: yes, role: .primary) {
                    open = nil
                    action()
                }
                ToastButton(title: "Not now") { open = nil }
            }
        }
    }
}

extension CallSoundController {
    /// Muting goes to the microphone that has the call.
    func runs(_ phone: @escaping (CallCommand) -> Void) -> (CallCommand) -> Void {
        { [weak self] command in
            if let self, self.sound.place != .phone, case .mute(let on) = command { self.mute(on) } else { phone(command) }
        }
    }
}

/// Half a row wide, with its words beside the icon. Stopping a recording never looks like ending the call.
private struct WideCallTile: View {
    @Environment(\.pixelPalette) private var palette
    let title: String
    let icon: String
    var isRecording = false
    var height: CGFloat = 42
    let action: () -> Void
    @State private var isHovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                PixelIcon(icon, size: 18, isFilled: true)
                    .foregroundStyle(icon == "fiber_manual_record" ? ToastButton.bad : palette.onSurface)
                Text(title)
                    .font(PixelFonts.uiFont(size: 13, weight: .semibold))
                    .lineLimit(1)
            }
            .foregroundStyle(palette.onSurface)
            .frame(maxWidth: .infinity)
            .frame(height: height)
            .background(isRecording ? ToastButton.bad.opacity(isHovered ? 0.42 : 0.30) : palette.onSurface.opacity(isHovered ? 0.17 : 0.10),
                        in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .rounded(14)))
        .onHover { isHovered = $0 }
        .animation(PixelMotion.fastEffects, value: isHovered)
    }
}

/// In the panel's header.
private struct CallRoundButton: View {
    enum Look { case plain, on, end }

    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    let title: String
    let icon: String
    let look: Look
    let action: () -> Void
    @State private var isHovered = false

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: 20, isFilled: true)
                .foregroundStyle(look == .end ? .white : look == .on ? palette.strong.text : palette.onSurface)
                .frame(width: 38, height: 38)
                .background(fill, in: Circle())
                .contentShape(Circle())
                .opacity(isEnabled ? 1 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
        .onHover { isHovered = $0 }
        .animation(PixelMotion.fastEffects, value: isHovered)
        .help(look == .end ? "End the call" : title)
        .accessibilityLabel(title)
    }

    private var fill: Color {
        switch look {
        case .plain: return palette.onSurface.opacity(isHovered ? 0.17 : 0.10)
        case .on: return palette.strong.color
        case .end: return ToastButton.bad.opacity(isHovered ? 0.88 : 1)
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
