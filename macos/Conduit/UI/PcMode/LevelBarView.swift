import ConduitHelpers
import SwiftUI

/// What the level bar shows.
@MainActor
final class LevelBarModel: ObservableObject {
    @Published private(set) var kind = LevelKind.volume
    @Published private(set) var level = PhoneLevel(value: 0, min: 0, max: 1)

    func set(_ kind: LevelKind, _ level: PhoneLevel) {
        if self.kind != kind { self.kind = kind }
        if self.level != level { self.level = level }
    }

    /// What the phone made of the level the bar shows, if it still shows that kind.
    func settle(_ kind: LevelKind, _ level: PhoneLevel) {
        if self.kind == kind { set(kind, level) }
    }
}

/// The phone's volume or brightness in a dark pill above the taskbar, while its shortcuts are used.
struct LevelBarView: View {
    @ObservedObject var model: LevelBarModel

    private static let barWidth: CGFloat = 200

    var body: some View {
        HStack(spacing: PcModeStyle.spaceMD) {
            PixelIcon(model.kind.icon(off: model.level.isOff), size: 18, isFilled: true)
                .foregroundColor(PcModeStyle.onSurface)
            ZStack(alignment: .leading) {
                Capsule().fill(PcModeStyle.outline)
                Capsule().fill(PcModeStyle.active)
                    .frame(width: Self.barWidth * CGFloat(model.level.fraction))
            }
            .frame(width: Self.barWidth, height: 6)
            // Another level is another bar: it does not glide over from the old one.
            .id(model.kind)
            .animation(PixelMotion.reduceMotion ? nil : PixelMotion.fastEffects, value: model.level.fraction)
            Text("\(Int((model.level.fraction * 100).rounded()))%")
                .font(PcModeStyle.monoSm)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
                .frame(width: 36, alignment: .trailing)
        }
        .padding(.horizontal, PcModeStyle.spaceLG)
        .frame(height: 40)
        .background(Capsule().fill(PcModeStyle.containerHigh.opacity(0.96)))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
        .environment(\.colorScheme, .dark)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(model.kind.title)
        .accessibilityValue("\(Int((model.level.fraction * 100).rounded())) percent")
    }
}
