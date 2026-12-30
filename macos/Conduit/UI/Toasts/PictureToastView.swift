import AppKit
import ConduitHelpers
import SwiftUI

/// A new picture's card, as it stands. Memory only.
@MainActor
final class PictureToastModel: ObservableObject {
    @Published var isBusy = false
    @Published var status: ToastStatus?
    @Published var isHovered = false
    /// There is writing in the picture.
    @Published var hasText = false
}

/// A screenshot or photo just taken on the phone: the picture, whole, with what can be done with it beside it.
struct PictureToastView: View {
    @ObservedObject var model: PictureToastModel
    let picture: ScreenshotInfo
    let image: NSImage?
    let onCopy: () -> Void
    let onSave: () -> Void
    let onCopyText: () -> Void
    let onClose: () -> Void

    @Environment(\.pixelPalette) private var palette

    var body: some View {
        HStack(alignment: .top, spacing: ToastMetrics.padding) {
            thumbnail
            VStack(alignment: .leading, spacing: 2) {
                ToastCaption(caption: "From your phone", time: "now").padding(.trailing, 26)
                Text(NewPicture.title(path: picture.vfsPath))
                    .font(PixelFonts.uiFont(size: 14.5, weight: .semibold))
                    .foregroundStyle(palette.onSurface)
                Text(picture.name)
                    .font(PixelFonts.uiFont(size: 12, weight: .regular))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .lineLimit(2)
                    .truncationMode(.middle)
                    .padding(.top, 1)
                Spacer(minLength: 10)
                if let status = model.status { ToastStatusLine(status: status).padding(.bottom, 8) }
                // A wide photo leaves room for two.
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) { buttons; textButton }
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 6) { buttons }
                        textButton
                    }
                }
                .disabled(model.isBusy)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(minHeight: 128)
        .padding(ToastMetrics.padding)
        .overlay(alignment: .topTrailing) {
            ToastCloseButton(isHovered: model.isHovered, action: onClose).padding(9)
        }
        .frame(width: ToastMetrics.width)
        .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private var buttons: some View {
        ToastButton(title: "Copy", icon: "content_copy", role: .primary, action: onCopy)
        ToastButton(title: "Save", icon: "download", action: onSave)
            .help("Save to Desktop")
            .accessibilityLabel("Save to Desktop")
    }

    @ViewBuilder private var textButton: some View {
        if model.hasText {
            ToastButton(title: "Copy text", icon: "notes", action: onCopyText)
                .help("Copy the writing in this picture")
        }
    }

    private var thumbnail: some View {
        let size = NewPicture.thumbnail(width: Double(image?.size.width ?? 0), height: Double(image?.size.height ?? 0))
        return Group {
            if let image {
                Image(nsImage: image).resizable().interpolation(.high)
            } else {
                PixelIcon("photo", size: 30)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(palette.onSurface.opacity(0.08))
            }
        }
        .frame(width: size.width, height: size.height)
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(palette.onSurface.opacity(0.12), lineWidth: 1))
        .accessibilityElement()
        .accessibilityLabel("Preview")
    }
}
