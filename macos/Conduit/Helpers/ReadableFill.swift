extension ThemeRGB {
    /// This colour, as much darker as white words on it need (4.5:1).
    public var underWhite: ThemeRGB {
        var color = self
        while ThemeRGB.white.contrast(with: color) < 4.5 { color = color.mixed(with: .black, 0.02) }
        return color
    }
}
