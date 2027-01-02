import ConduitHelpers
import SwiftUI

/// The files of a folder, a search or a media tab, as a list or as tiles. Only what is on screen
/// is built, and only that asks for its picture.
struct FilesListing<Menu: View>: View {
    @Environment(\.pixelGlass) private var glass
    @Environment(\.pixelSurfacePlace) private var place
    @ObservedObject var selection: FilePicker
    let store: FileBrowserStore
    let files: [FileItem]
    let layout: FilesLayout
    /// Names the folder of each file, where they come from many.
    let showsLocation: Bool
    let bottomSpace: CGFloat
    /// The next page is on its way.
    var isLoadingMore = false
    /// Files close to the end came into view.
    var onNearEnd: (() -> Void)?
    /// Double-click, and the button of a row.
    let activate: (FileItem) -> Void
    /// The menu for these files: the one clicked, or the whole selection it is part of.
    @ViewBuilder let menu: ([FileItem]) -> Menu

    var body: some View {
        GeometryReader { page in
            ScrollView {
                VStack(spacing: 14) {
                    if layout == .list { list } else { tiles }
                    if isLoadingMore { ProgressView().controlSize(.small) }
                }
                .padding(.bottom, bottomSpace)
                .frame(minHeight: page.size.height, alignment: .top)
                .background { BesideFiles { selection.clear() } }
            }
        }
        .onChange(of: files.map(\.path)) { selection.keep(only: $0) }
    }

    /// A few screens before the end.
    private var last: Set<String> { onNearEnd == nil ? [] : Set(files.suffix(60).map(\.path)) }

    private var list: some View {
        let last = self.last
        return LazyVStack(spacing: 2) {
            ForEach(Array(files.enumerated()), id: \.element.path) { index, item in
                FileRow(
                    item: item,
                    position: .position(index: index, count: files.count),
                    isSelected: selection.picked.contains(item.path),
                    showsLocation: showsLocation,
                    store: store,
                    isBlurred: store.privacyBlurEnabled,
                    mouse: { mouse(item, isTarget: $0) },
                    tick: { tick(item) },
                    activate: { activate(item) },
                    menu: { menu(targets(item)) }
                )
                .onAppear { if last.contains(item.path) { onNearEnd?() } }
            }
        }
        .environment(\.pixelSurfacePlace, glass == nil ? place : .inside)
        .background { PixelGlassBacking(shape: RoundedRectangle(cornerRadius: 24, style: .continuous)) }
    }

    private var tiles: some View {
        let last = self.last
        return LazyVGrid(columns: [GridItem(.adaptive(minimum: 152, maximum: 200), spacing: 14)], spacing: 14) {
            ForEach(files, id: \.path) { item in
                FileTile(
                    item: item,
                    isSelected: selection.picked.contains(item.path),
                    isPicking: !selection.picked.isEmpty,
                    store: store,
                    isBlurred: store.privacyBlurEnabled,
                    mouse: { mouse(item, isTarget: $0) },
                    tick: { tick(item) },
                    activate: { activate(item) },
                    menu: { menu(targets(item)) }
                )
                .onAppear { if last.contains(item.path) { onNearEnd?() } }
            }
        }
    }

    private func targets(_ item: FileItem) -> [FileItem] {
        selection.picked.contains(item.path) ? files.filter { selection.picked.contains($0.path) } : [item]
    }

    /// Adds a file to the selection or takes it out; with ⇧ all up to it.
    private func tick(_ item: FileItem) {
        selection.click(item.path, command: true, shift: NSApp.currentEvent?.modifierFlags.contains(.shift) == true, in: files.map(\.path))
    }

    private func mouse(_ item: FileItem, isTarget: Binding<Bool>) -> FileMouse {
        FileMouse(
            item: item,
            isSelected: selection.picked.contains(item.path),
            click: { selection.click(item.path, command: $0, shift: $1, in: files.map(\.path)) },
            open: { activate(item) },
            drag: {
                let items = targets(item).filter { !FormatHelpers.isProtectedRoot($0.path) }
                guard let link = store.jobs.currentLink, !items.isEmpty else { return nil }
                return FileDragOut(items: items, link: link)
            },
            jobs: store.jobs,
            isTarget: isTarget
        )
    }
}

/// The circle that selects a file without any key held.
private struct FileTick: View {
    @Environment(\.pixelPalette) private var palette
    let isOn: Bool
    let name: String
    /// Over a picture it brings its own ground.
    var isOnPicture = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            ZStack {
                if isOn {
                    Circle().fill(palette.primary)
                    PixelIcon("check", size: 15, weight: .bold).foregroundStyle(palette.onPrimary)
                } else {
                    if isOnPicture { Circle().fill(palette.surface.opacity(0.72)) }
                    Circle().strokeBorder(isOnPicture ? palette.onSurface : palette.outline, lineWidth: 1.5)
                }
            }
            .frame(width: 22, height: 22)
            // Easy to hit, and a miss doesn't land on the file.
            .padding(7)
            .contentShape(Rectangle())
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
        .help(isOn ? "Take it out of the selection" : "Select")
        .accessibilityLabel("Select \(name)")
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

private struct FileRow<Menu: View>: View {
    @Environment(\.pixelPalette) private var palette
    let item: FileItem
    let position: PixelSegmentPosition
    let isSelected: Bool
    let showsLocation: Bool
    let store: FileBrowserStore
    let isBlurred: Bool
    let mouse: (Binding<Bool>) -> FileMouse
    let tick: () -> Void
    let activate: () -> Void
    @ViewBuilder let menu: () -> Menu
    /// Something is dragged over this folder.
    @State private var isTarget = false

    var body: some View {
        let text = isSelected ? palette.onSecondaryContainer : palette.onSurface
        let detail = isSelected ? palette.onSecondaryContainer.opacity(0.8) : palette.onSurfaceVariant
        PixelGroupRow(position: position, useHighestOnHover: !isSelected,
                      baseColor: isTarget ? palette.primaryContainer.opacity(0.35) : isSelected ? palette.secondaryContainer : nil,
                      padding: EdgeInsets()) {
            HStack(spacing: 14) {
                FileTick(isOn: isSelected, name: item.name, action: tick)
                    .padding(.trailing, -8)

                HStack(spacing: 14) {
                    FilePicture(item: item, px: FileThumbKey.row, iconSize: 20, thumbs: store.thumbs)
                        .frame(width: 40, height: 40)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                        .blur(radius: isBlurred && FileThumbKey(item, px: FileThumbKey.row) != nil ? 6 : 0)

                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.name)
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(text)
                            .lineLimit(1)
                            .blur(radius: isBlurred ? 6 : 0)

                        HStack(spacing: 8) {
                            Text(item.isDir ? "Folder" : FormatHelpers.formatBytes(item.size))
                                .font(PixelTypography.numeric(12, weight: .regular))
                                .foregroundStyle(detail)
                            Text("·")
                                .foregroundStyle(palette.outline)
                            Text(FileDates.text(item.mtimeMs))
                                .font(PixelTypography.numeric(12, weight: .regular))
                                .foregroundStyle(detail)
                            if showsLocation {
                                Text("·")
                                    .foregroundStyle(palette.outline)
                                Text(FileSearch.locationLabel(forPath: item.path))
                                    .font(PixelTypography.labelSmall)
                                    .foregroundStyle(detail)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .blur(radius: isBlurred ? 6 : 0)
                            }
                        }
                    }

                    Spacer(minLength: 8)
                }
                // Clicks and drags go to the mouse layer behind.
                .allowsHitTesting(false)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(isSelected ? .isSelected : [])

                HStack(spacing: 6) {
                    PixelPillButton(item.isDir ? "Open" : "Download", icon: item.isDir ? "folder_open" : "download",
                                    role: .surface, height: 30, action: activate)

                    SwiftUI.Menu {
                        menu()
                    } label: {
                        Circle()
                            .fill(palette.surfaceContainerLow)
                            .frame(width: 30, height: 30)
                            .overlay {
                                PixelIcon("more_vert", size: 17)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                    }
                    .menuStyle(.button)
                    .buttonStyle(.plain)
                    .fixedSize()
                    .accessibilityLabel("More")
                }
            }
            .padding(EdgeInsets(top: 12, leading: 9, bottom: 12, trailing: 14))
            .background { mouse($isTarget) }
        }
        .contextMenu { menu() }
    }
}

private struct FileTile<Menu: View>: View {
    @Environment(\.pixelPalette) private var palette
    let item: FileItem
    let isSelected: Bool
    /// Something is selected: every tile shows its circle.
    let isPicking: Bool
    let store: FileBrowserStore
    let isBlurred: Bool
    let mouse: (Binding<Bool>) -> FileMouse
    let tick: () -> Void
    let activate: () -> Void
    @ViewBuilder let menu: () -> Menu
    @State private var isTarget = false
    @State private var isHovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            FilePicture(item: item, px: FileThumbKey.tile, iconSize: 28, thumbs: store.thumbs)
                .frame(height: 120)
                .frame(maxWidth: .infinity)
                .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
                .blur(radius: isBlurred && FileThumbKey(item, px: FileThumbKey.tile) != nil ? 12 : 0)

            VStack(alignment: .leading, spacing: 2) {
                Text(item.name)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(isSelected ? palette.onSecondaryContainer : palette.onSurface)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .blur(radius: isBlurred ? 6 : 0)
                Text(item.isDir ? "Folder" : FormatHelpers.formatBytes(item.size))
                    .font(PixelTypography.numeric(11, weight: .regular))
                    .foregroundStyle(isSelected ? palette.onSecondaryContainer.opacity(0.8) : palette.onSurfaceVariant)
            }
            .padding(.horizontal, 4)
        }
        .padding(10)
        .allowsHitTesting(false)
        .background { mouse($isTarget) }
        .pixelSurface(isTarget ? palette.primaryContainer.opacity(0.35) : isSelected ? palette.secondaryContainer : palette.surfaceContainer,
                      in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        .contextMenu { menu() }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction(.default, activate)
        .accessibilityAction(named: isSelected ? "Take out of the selection" : "Select", tick)
        .overlay(alignment: .topLeading) {
            if isPicking || isHovered {
                FileTick(isOn: isSelected, name: item.name, isOnPicture: true, action: tick)
                    .padding(9)
                    .transition(.opacity)
                    .accessibilityHidden(true)
            }
        }
        .onHover { isHovered = $0 }
        .animation(PixelMotion.fastEffects, value: isPicking || isHovered)
        // Keyboard: Return / Space does what a double-click does.
        .pixelKeyboardFocus(.rounded(24), action: activate)
        .help(isBlurred ? "" : item.name)
    }
}

/// A photo's or video's small picture, or the icon of its kind. Fills its frame.
private struct FilePicture: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var thumbs: FileThumbs
    private let item: FileItem
    private let key: FileThumbKey?
    private let iconSize: CGFloat
    @State private var loaded: (key: FileThumbKey, image: CGImage)?

    init(item: FileItem, px: UInt16, iconSize: CGFloat, thumbs: FileThumbs) {
        self.item = item
        self.iconSize = iconSize
        self.thumbs = thumbs
        key = FileThumbKey(item, px: px)
    }

    private struct Wish: Equatable {
        let key: FileThumbKey?
        let epoch: Int
    }

    var body: some View {
        // What is in memory shows at once; a picture of a replaced file never does.
        let image = key.flatMap { key in loaded?.key == key ? loaded?.image : thumbs.ready(key) }
        ZStack {
            Rectangle()
                .fill(item.isDir ? palette.accent.opacity(0.20) : palette.surfaceContainerLow)
            if let image {
                Color.clear
                    .overlay {
                        FillingPicture(image: image)
                    }
                    .clipped()
                    .transition(.opacity)
            } else {
                PixelIcon(item.isDir ? "folder" : Self.icon(for: item.mime), size: iconSize, isFilled: item.isDir)
                    .foregroundStyle(item.isDir ? palette.accent : palette.onSurfaceVariant)
            }
        }
        // Cancelled when the cell scrolls away.
        .task(id: Wish(key: key, epoch: thumbs.epoch)) {
            guard let key, loaded?.key != key else { return }
            guard let image = await thumbs.image(for: key), !Task.isCancelled else { return }
            withAnimation(PixelMotion.defaultEffects) { loaded = (key, image) }
        }
        // Only `thumbs` keeps pictures, within its budget.
        .onDisappear { loaded = nil }
        .accessibilityHidden(true)
    }

    static func icon(for mime: String) -> String {
        if mime.hasPrefix("image/") { return "photo" }
        if mime.hasPrefix("video/") { return "movie" }
        if mime.hasPrefix("audio/") { return "audiotrack" }
        if mime.hasPrefix("text/") { return "description" }
        if mime.contains("pdf") { return "picture_as_pdf" }
        if mime.contains("zip") || mime.contains("compressed") { return "folder_zip" }
        return "description"
    }
}

@MainActor
private enum FileDates {
    private static let formatter: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .medium
        f.timeStyle = .short
        return f
    }()

    static func text(_ ms: Int64) -> String { formatter.string(from: Date(timeIntervalSince1970: Double(ms) / 1000)) }
}
