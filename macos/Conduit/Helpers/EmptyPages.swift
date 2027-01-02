/// What a page says that has nothing to show without the phone, and the one button that leads on.
extension HomeStep {
    public var awayTitle: String { self == .pair ? "No phone yet" : "Your phone isn't connected" }

    /// `what`: "Its files".
    public func awayText(_ what: String) -> String {
        "\(what) show up here once it is \(self == .pair ? "set up" : "connected")."
    }

    /// None while Conduit is looking for the phone already.
    public var leadsOn: String? {
        switch self {
        case .pair: return "Set up your phone"
        case .connect: return "Connect"
        case .pairAgain, .tryNow: return button
        case .wait: return nil
        }
    }
}
