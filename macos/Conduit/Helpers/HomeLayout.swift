/// How Home shows Now Playing; chosen in Settings.
public enum PlayerStyle: String, CaseIterable, Identifiable, Sendable {
    /// Across the top.
    case horizontal
    /// A tall card at the side.
    case vertical

    public var id: String { rawValue }

    /// Unknown or missing: horizontal.
    public init(saved: String?) {
        self = saved.flatMap(PlayerStyle.init(rawValue:)) ?? .horizontal
    }
}

/// Where Home puts its parts for a style, a content width, and whether something is playing.
public struct HomeArrangement: Equatable, Sendable {
    public enum Player: Equatable, Sendable {
        case top, side
        /// Nothing to play: the controls move up.
        case none
    }

    public enum Alerts: Equatable, Sendable {
        /// Side by side under the cards.
        case row
        /// In the side column, while no player needs it.
        case side
        case stack
    }

    public let player: Player
    public let tileColumns: Int
    public let alerts: Alerts
    /// Width of the side column; nil without one.
    public let sideWidth: Double?

    /// Below this width everything stacks.
    static let twoColumnWidth = 820.0

    public init(style: PlayerStyle, width: Double, hasMedia: Bool) {
        let wide = width >= Self.twoColumnWidth
        if style == .vertical, wide {
            player = hasMedia ? .side : .none
            tileColumns = 2
            alerts = hasMedia ? .row : .side
            sideWidth = min(max(width * 0.385, 350), 430)
        } else {
            player = hasMedia ? .top : .none
            tileColumns = wide ? 3 : 2
            alerts = wide ? .row : .stack
            sideWidth = nil
        }
    }

    // MARK: Sizes the view uses

    /// Three cards beside each other are so narrow that the clipboard's can't hold all its buttons and its words.
    public static func isTight(width: Double) -> Bool { (width - 2 * tileSpacing) / 3 < 325 }

    public static let headerHeight = 68.0
    static let maxPlayerHeight = 252.0
    /// What the wide player's content needs.
    static let minPlayerHeight = 238.0
    static let minTallPlayerHeight = 320.0
    public static let sectionSpacing = 18.0
    public static let tileHeight = 68.0
    public static let tileSpacing = 12.0
    /// "Quick controls" with the space under it.
    public static let sectionTitleHeight = 34.0
    public static let topPadding = 8.0
    static let quickControlCount = 6
    /// Bottom edge of the window to the top of the navigation pill.
    public static let pillTopInset = 74.0
    /// Kept free above the pill.
    static let pillGap = 3.0

    // `viewport` is the height of the scroll area: the window without its title bar.

    /// The wide player gives up a little height in a small window, for the controls under it.
    public static func playerHeight(viewport: Double) -> Double {
        let rest = topPadding + headerHeight + 2 * sectionSpacing + sectionTitleHeight + tilesHeight(columns: 3)
        return min(max(viewport - pillTopInset - pillGap - rest, minPlayerHeight), maxPlayerHeight)
    }

    /// The most the tall player may take, so its buttons stay above the pill.
    public static func tallPlayerHeight(viewport: Double) -> Double {
        max(viewport - topPadding - headerHeight - sectionSpacing - pillTopInset - tileSpacing, minTallPlayerHeight)
    }

    /// Bottom of the quick controls from the top of the scroll area, with no banner or call above them.
    func quickControlsBottom(viewport: Double) -> Double {
        let above: Double
        switch player {
        case .top: above = Self.playerHeight(viewport: viewport) + Self.sectionSpacing
        case .side, .none: above = 0
        }
        return Self.topPadding + Self.headerHeight + Self.sectionSpacing + above + Self.sectionTitleHeight
            + Self.tilesHeight(columns: tileColumns)
    }

    private static func tilesHeight(columns: Int) -> Double {
        let rows = Double((quickControlCount + columns - 1) / columns)
        return rows * tileHeight + (rows - 1) * tileSpacing
    }
}
