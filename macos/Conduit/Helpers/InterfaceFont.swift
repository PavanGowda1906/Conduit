/// The face of labels and headings. Only what is bundled, or macOS's own.
public enum InterfaceFont: String, CaseIterable, Sendable {
    /// Plus Jakarta Sans.
    case expressive
    /// San Francisco.
    case system

    public var title: String { self == .expressive ? "Expressive" : "System" }

    public init(saved: String?) { self = saved.flatMap(InterfaceFont.init) ?? .expressive }
}
