import Combine
import SwiftUI

/// Re-renders only `content` when `object` publishes (HANDOFF Task 11). The latency figure,
/// battery and Now Playing live in small models; a view that shows one wraps just that part in
/// `Observing`, so a ping every 15 s or a battery push does not re-render the whole screen.
struct Observing<Object: ObservableObject, Content: View>: View {
    @ObservedObject private var object: Object
    private let content: (Object) -> Content

    init(_ object: Object, @ViewBuilder content: @escaping (Object) -> Content) {
        self.object = object
        self.content = content
    }

    var body: some View { content(object) }
}
