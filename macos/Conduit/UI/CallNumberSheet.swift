import ConduitHelpers
import SwiftUI

/// "Call a number": it closes by itself once the phone has the call, which then shows like any other.
struct CallNumberSheet: View {
    @ObservedObject var starter: CallStarter
    @Environment(\.pixelPalette) private var palette
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let number = PhoneNumber(starter.text)
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                ZStack {
                    Circle().fill(palette.primaryContainer).frame(width: 40, height: 40)
                    PixelIcon("call", size: 20, isFilled: true)
                        .foregroundStyle(palette.onPrimaryContainer)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(OwnCall.title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(OwnCall.detail)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }

            CommandField(text: $starter.text, placeholder: ContactSearch.field, color: NSColor(palette.onSurface), hint: NSColor(palette.onSurfaceVariant),
                         move: starter.move, submit: enter, cancel: { dismiss() })
                .frame(height: 24)
                .padding(.horizontal, 16)
                .frame(height: 44)
                .background(palette.surfaceContainerLow, in: Capsule())
                .disabled(starter.isBusy)
                .onChange(of: starter.text) { _ in starter.typed() }

            people

            if let status = starter.status {
                ToastStatusLine(status: status, lines: 4)
            }

            HStack(spacing: 10) {
                Spacer()
                PixelPillButton("Close", role: .surface, height: 38) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                PixelPillButton("Call", icon: "call", role: .primary, height: 38, action: call)
                    .disabled(number == nil || starter.isBusy)
            }
        }
        .padding(24)
        .frame(width: 420)
        .background(palette.surfaceContainerHigh)
        .onAppear { starter.typed() }
        .onDisappear {
            starter.forgetPeople()
            starter.forgetStatus()
            if !starter.isBusy { starter.text = "" }
        }
        .onChange(of: starter.own.isUp) { if $0 { dismiss() } }
    }

    /// As high as long as people can be found, so that the window doesn't jump at every key.
    @ViewBuilder private var people: some View {
        switch starter.search.answer {
        case .people(let found):
            Group {
                if found.isEmpty {
                    note(starter.search.hint(starter.text) ?? "")
                } else {
                    list(found)
                }
            }
            .frame(height: ContactRow.height * 4.5)
            .disabled(starter.isBusy)
        case .notAllowed:
            HStack(alignment: .top, spacing: 14) {
                PixelIcon("contacts", size: 22)
                    .foregroundStyle(palette.onSurfaceVariant)
                VStack(alignment: .leading, spacing: 8) {
                    Text(ContactSearch.allowTitle)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(ContactSearch.allowDetail)
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                    PixelPillButton(ContactSearch.allow, role: .tonal, height: 32) { starter.askPhoneForContacts() }
                        .disabled(starter.isBusy)
                }
                Spacer(minLength: 0)
            }
            .padding(16)
            .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        case .tooOld, .failed, nil:
            if let hint = starter.search.hint(starter.text) { note(hint) }
        }
    }

    private func note(_ words: String) -> some View {
        Text(words)
            .font(PixelTypography.bodyMedium)
            .foregroundStyle(palette.onSurfaceVariant)
            .frame(maxWidth: .infinity)
    }

    private func list(_ found: [ContactMatch]) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 2) {
                    ForEach(Array(found.enumerated()), id: \.element.id) { index, person in
                        ContactRow(person: person, isSelected: index == starter.search.selected, isPicked: person == starter.search.picked) { starter.pick(person) }
                    }
                }
            }
            .onChange(of: starter.search.selected) { index in
                if let index, found.indices.contains(index) { proxy.scrollTo(found[index].id) }
            }
        }
    }

    private func enter() {
        switch starter.search.enter(starter.text) {
        case .pick(let person): starter.pick(person)
        case .call: call()
        case .nothing: NSSound.beep()
        }
    }

    private func call() {
        guard let number = PhoneNumber(starter.text) else { return NSSound.beep() }
        starter.call(number)
    }
}

private struct ContactRow: View {
    static let height: CGFloat = 48

    @Environment(\.pixelPalette) private var palette
    let person: ContactMatch
    let isSelected: Bool
    let isPicked: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                PixelIcon(person.isFavourite ? "star" : "person", size: 19, isFilled: isSelected || person.isFavourite)
                    .foregroundStyle(isSelected ? palette.onSecondaryContainer : palette.onSurfaceVariant)
                    .frame(width: 28)
                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: person.name)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(isSelected ? palette.onSecondaryContainer : palette.onSurface)
                    Text(verbatim: person.line)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(isSelected ? palette.onSecondaryContainer.opacity(0.8) : palette.onSurfaceVariant)
                }
                .lineLimit(1)
                Spacer(minLength: 8)
                if isPicked {
                    PixelIcon("check", size: 18)
                        .foregroundStyle(palette.onSecondaryContainer)
                }
            }
            .padding(.horizontal, 12)
            .frame(height: Self.height)
            .background(isSelected ? palette.secondaryContainer : .clear, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(false)
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }
}
