import ConduitHelpers
import SwiftUI

/// Where the track is, and with a phone that reports it, the times beside it and a drag to seek.
struct PlayerTimeline: View {
    @Environment(\.pixelMotion) private var motion
    /// Nil with an older companion: the bare line.
    let state: PlayerState?
    let media: MediaInfo
    let isTall: Bool
    let ink: NowPlayingCard.Ink
    let onSeek: (Int64) -> Void

    /// What a drag belongs to: it ends without a seek when any of this changes under the pointer.
    private struct Track: Equatable {
        let name: [String]
        let durationMs: Int64
        let canSeek: Bool
    }

    /// 0...1 while the pointer is down.
    @State private var drag: Double?
    @State private var hovering = false
    /// Moved on when the shown second changes, and not at all while nothing moves.
    @State private var now = Date()

    private var track: Track {
        Track(name: media.track, durationMs: state?.durationMs ?? 0, canSeek: state?.canSeek == true)
    }

    var body: some View {
        // A container that outlives both of its contents, for the modifiers.
        ZStack {
            if let state {
                line(state)
            } else {
                PixelSquigglyProgress(isPlaying: media.isPlaying, trackColor: ink.track, playedColor: ink.played)
            }
        }
        .onChange(of: track) { _ in drag = nil }
        .task(id: Clock(state: state, isVisible: motion.isWindowVisible)) {
            now = Date()
            guard motion.isWindowVisible, let state else { return }
            while let next = state.nextSecond(after: Date()) {
                try? await Task.sleep(nanoseconds: UInt64(max(next.timeIntervalSinceNow, 0.01) * 1_000_000_000))
                guard !Task.isCancelled else { return }
                now = Date()
            }
        }
    }

    private struct Clock: Equatable {
        let state: PlayerState?
        let isVisible: Bool
    }

    private func line(_ state: PlayerState) -> some View {
        let position = drag.map { Int64($0 * Double(state.durationMs)) } ?? state.position(at: now)
        let total = state.durationMs > 0 ? PlayerTime.text(state.durationMs) : nil
        return HStack(spacing: 12) {
            HStack(spacing: 0) {
                Text(PlayerTime.text(position))
                // The wide card's right end lies on the sharp picture, which may be too bright for text.
                if !isTall, let total { Text(" / \(total)").foregroundStyle(ink.muted) }
            }
            bar(state)
            if isTall, let total { Text(total).foregroundStyle(ink.muted) }
        }
        .font(PixelTypography.labelMedium.monospacedDigit())
        .foregroundStyle(ink.text)
        .lineLimit(1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Position")
        .accessibilityValue(PlayerTime.text(position) + (total.map { " of \($0)" } ?? ""))
        .accessibilityAdjustableAction { step(forward: $0 == .increment) }
    }

    private func step(forward: Bool) {
        guard let state, state.canSeek else { return }
        onSeek(state.skipTarget(by: forward ? 10 : -10, at: Date()))
    }

    private func bar(_ state: PlayerState) -> some View {
        let canDrag = state.canSeek && state.durationMs > 0
        // With Reduce Motion nothing glides: it takes a step with each second shown.
        let run = motion.allowsContinuousAnimation ? state.progress : state.progress.map { ProgressRun(value: $0.value(at: now)) }
        return GeometryReader { proxy in
            PixelSquigglyProgress(
                isPlaying: media.isPlaying, progress: drag.map { ProgressRun(value: $0) } ?? run, trackColor: ink.track, playedColor: ink.played,
                isThumbLarge: hovering && canDrag || drag != nil
            )
            .frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { value in
                        // Only a new press starts one: the track may have changed under a held pointer.
                        guard drag != nil || value.translation == .zero else { return }
                        let inset = PixelSquigglyProgress.inset
                        drag = min(max((value.location.x - inset) / max(proxy.size.width - 2 * inset, 1), 0), 1)
                    }
                    .onEnded { _ in
                        if let drag { onSeek(Int64(drag * Double(state.durationMs))) }
                        drag = nil
                    },
                including: canDrag ? .all : .none
            )
            .onHover { hovering = $0 }
        }
        // Easier to hit than it looks.
        .frame(height: 30)
        .focusableSlider(isOn: canDrag, step: step(forward:))
        .padding(.vertical, -6)
    }
}

private extension View {
    /// Left / Right work it once it has keyboard focus.
    @ViewBuilder
    func focusableSlider(isOn: Bool, step: @escaping (Bool) -> Void) -> some View {
        pixelKeyboardFocus(.capsule, onHorizontalMove: step).disabled(!isOn)
    }
}

/// A round button on the card.
struct PlayerButton: View {
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false
    let icon: String
    let label: String
    let ink: NowPlayingCard.Ink
    var size: CGFloat = 44
    var isFilled = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: size / 2, isFilled: isFilled)
                .foregroundStyle(ink.text)
                .frame(width: size, height: size)
                .background(hovering && isEnabled ? ink.buttonHover : ink.button, in: Circle())
        }
        .buttonStyle(PixelTactileButtonStyle())
        .opacity(isEnabled ? 1 : 0.4)
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(label)
        .accessibilityLabel(label)
    }
}

/// One of the controls an app may or may not offer.
struct PlayerItemButton: View {
    let item: PlayerSlots.Item
    let state: PlayerState
    let player: PhonePlayer
    let ink: NowPlayingCard.Ink
    let size: CGFloat
    /// A button without a usable icon shows its label; only its first letter where space is short.
    let hasRoomForLabels: Bool

    var body: some View {
        switch item {
        case .back:
            PlayerButton(icon: "replay_10", label: "Back 10 seconds", ink: ink, size: size) { player.skip(seconds: -10) }
        case .forward:
            PlayerButton(icon: "forward_10", label: "Forward 10 seconds", ink: ink, size: size) { player.skip(seconds: 10) }
        case .heart:
            rating(.up, icon: "favorite", label: state.rating == .up ? "Remove like" : "Like")
        case .thumbUp:
            rating(.up, icon: "thumb_up", label: state.rating == .up ? "Remove like" : "Like")
        case .thumbDown:
            rating(.down, icon: "thumb_down", label: state.rating == .down ? "Remove dislike" : "Dislike")
        case .speed:
            Menu {
                PlayerSpeedChoices(state: state, player: player)
            } label: {
                Text(PlayerSpeed.label(state.speed))
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(ink.text)
                    .padding(.horizontal, 8)
                    .frame(minWidth: size, minHeight: size, maxHeight: size)
                    .background(ink.button, in: Capsule())
                    .contentShape(Capsule())
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .fixedSize()
            // The keyboard changes it in place; it cannot open a SwiftUI menu.
            .pixelKeyboardFocus(.capsule, onHorizontalMove: { faster in
                if let speed = PlayerSpeed.next(after: state.speed, faster: faster) { player.change(.speed(speed)) }
            })
            .help("Speed")
            .accessibilityLabel("Speed")
            .accessibilityValue(PlayerSpeed.label(state.speed))
        case .own(let button):
            PlayerOwnButton(icons: player.icons, button: button, package: state.package, ink: ink, size: size,
                            hasRoomForLabel: hasRoomForLabels) { player.press(button) }
        }
    }

    private func rating(_ value: PlayerState.Rating, icon: String, label: String) -> some View {
        PlayerButton(icon: icon, label: label, ink: ink, size: size, isFilled: state.rating == value) {
            player.change(.rate(state.rating == value ? .none : value))
        }
    }
}

struct PlayerSpeedChoices: View {
    let state: PlayerState
    let player: PhonePlayer

    var body: some View {
        ForEach(PlayerSpeed.choices, id: \.self) { speed in
            Toggle(PlayerSpeed.label(speed), isOn: Binding(
                get: { abs(state.speed - speed) < 0.01 },
                set: { _ in player.change(.speed(speed)) }
            ))
        }
    }
}

/// A button of the playing app, with the app's own icon.
private struct PlayerOwnButton: View {
    @ObservedObject var icons: PlayerIconStore
    @State private var hovering = false
    let button: PlayerState.Button
    let package: String
    let ink: NowPlayingCard.Ink
    let size: CGFloat
    let hasRoomForLabel: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            face
                .foregroundStyle(ink.text)
                .frame(minWidth: size, minHeight: size, maxHeight: size)
                .background(hovering ? ink.buttonHover : ink.button, in: Capsule())
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(button.label)
        .accessibilityLabel(button.label)
    }

    @ViewBuilder
    private var face: some View {
        switch icons.icon(button, package: package) {
        case .image(let image):
            Image(decorative: image, scale: 1)
                .renderingMode(.template)
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fit)
                .frame(width: size / 2, height: size / 2)
        case .missing:
            if hasRoomForLabel {
                Text(button.label)
                    .font(PixelTypography.labelMedium)
                    .lineLimit(1)
                    .frame(maxWidth: 110)
                    .fixedSize(horizontal: true, vertical: false)
                    .padding(.horizontal, 12)
            } else {
                Text(button.label.prefix(1).uppercased())
                    .font(PixelTypography.labelLarge)
            }
        case nil:
            Color.clear.frame(width: size / 2, height: size / 2)
        }
    }
}

/// The phone's volume: click the icon to mute, drag to set.
struct PlayerVolume: View {
    let level: Int
    let maximum: Int
    let ink: NowPlayingCard.Ink
    let onChange: (Int) -> Void
    /// The last level that could be heard, for unmuting; of no use for another output.
    @State private var audible: Scale?
    @GestureState private var isDragging = false

    private struct Scale: Equatable {
        let level: Int
        let maximum: Int
    }

    private static let width: CGFloat = 72

    var body: some View {
        HStack(spacing: 8) {
            Button {
                let known = audible.flatMap { $0.maximum == maximum ? $0.level : nil }
                set(level > 0 ? 0 : known ?? max(maximum / 3, 1))
            } label: {
                PixelIcon(level == 0 ? "volume_off" : level * 2 < maximum ? "volume_down" : "volume_up", size: 16, isFilled: true)
                    .contentShape(Rectangle())
            }
            .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
            .help(level == 0 ? "Unmute the phone" : "Mute the phone")
            .accessibilityLabel(level == 0 ? "Unmute the phone" : "Mute the phone")

            ZStack(alignment: .leading) {
                Capsule().fill(ink.track)
                Capsule().fill(ink.text)
                    .frame(width: Self.width * CGFloat(min(max(level, 0), maximum)) / CGFloat(maximum))
            }
            .frame(width: Self.width, height: 5)
            .frame(height: 26)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0)
                .updating($isDragging) { _, dragging, _ in dragging = true }
                .onChanged { set(Int(($0.location.x / Self.width * CGFloat(maximum)).rounded())) })
            .focusableSlider(isOn: true) { set(level + ($0 ? 1 : -1)) }
            .padding(.vertical, -6)
            .help("Phone volume")
            .accessibilityElement()
            .accessibilityLabel("Phone volume")
            .accessibilityValue("\(level * 100 / maximum) percent")
            .accessibilityAdjustableAction { set(level + ($0 == .increment ? 1 : -1)) }
        }
        .foregroundStyle(ink.text)
        .padding(.leading, 10)
        .padding(.trailing, 14)
        .padding(.vertical, 6)
        .background(ink.chip, in: Capsule())
        .onAppear { remember(isDragging: false) }
        .onChange(of: Scale(level: level, maximum: maximum)) { _ in remember(isDragging: isDragging) }
        .onChange(of: isDragging, perform: remember(isDragging:))
    }

    /// Not the levels that a drag down to 0 only passes through.
    private func remember(isDragging: Bool) {
        if level > 0, !isDragging { audible = Scale(level: level, maximum: maximum) }
    }

    private func set(_ wanted: Int) {
        let next = min(max(wanted, 0), maximum)
        if next != level { onChange(next) }
    }
}
