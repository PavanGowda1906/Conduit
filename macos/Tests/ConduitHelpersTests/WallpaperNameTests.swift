import ConduitHelpers
import Testing

@Suite struct WallpaperNameTests {
    @Test func namesPeopleKnowAreShown() {
        #expect(WallpaperName.shown("Sonoma Horizon") == "Sonoma Horizon")
        #expect(WallpaperName.shown("IMG_2041") == "IMG_2041")
        #expect(WallpaperName.shown("facade") == "facade")
    }

    @Test func idsAreNot() {
        #expect(WallpaperName.shown("4379572E-0A19-48E7-993E-40BD49DD9A82") == nil)
        #expect(WallpaperName.shown("9f86d081884c7d659a2feaa0c55ad015") == nil)
        #expect(WallpaperName.shown("  ") == nil)
    }
}
