import ConduitHelpers
import SwiftUI

/// The files picked on the Files page.
@MainActor
final class FilePicker: ObservableObject {
    @Published private(set) var picked = FileSelection()

    func click(_ path: String, command: Bool, shift: Bool, in order: [String]) {
        picked.click(path, command: command, shift: shift, in: order)
    }

    func selectAll(_ order: [String]) { picked.selectAll(order) }

    func clear() {
        if !picked.isEmpty { picked.clear() }
    }

    func keep(only order: [String]) {
        var next = picked
        next.keep(only: order)
        if next != picked { picked = next }
    }
}
