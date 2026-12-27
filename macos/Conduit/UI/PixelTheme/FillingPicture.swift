import SwiftUI

/// A picture that fills whatever it is laid on. What `.clipped()` cuts off is only invisible: SwiftUI still gives it
/// the mouse, and a square cover on a wide card took the clicks of everything above the card. So it takes none.
struct FillingPicture: View {
    let image: CGImage
    var interpolation: Image.Interpolation = .medium

    var body: some View {
        Image(decorative: image, scale: 1)
            .resizable()
            .interpolation(interpolation)
            .aspectRatio(contentMode: .fill)
            .allowsHitTesting(false)
    }
}
