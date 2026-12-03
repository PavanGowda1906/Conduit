import ConduitHelpers
import CoreGraphics
import Testing

@Suite struct AppDrawerSearchTests {
    @Test func emptyQueryMatchesEverything() {
        #expect(AppDrawerSearch.matches(query: "", label: "Settings", package: "com.android.settings"))
        #expect(AppDrawerSearch.matches(query: "   ", label: "Settings", package: "com.android.settings"))
        #expect(AppDrawerSearch.terms("  ").isEmpty)
    }

    @Test func matchesLabelOrPackageIgnoringCaseAndDiacritics() {
        #expect(AppDrawerSearch.matches(query: "SETT", label: "Settings", package: "com.android.settings"))
        #expect(AppDrawerSearch.matches(query: "cafe", label: "Café Menu", package: "org.example.menu"))
        #expect(AppDrawerSearch.matches(query: "CAFÉ", label: "Cafe Menu", package: "org.example.menu"))
        #expect(AppDrawerSearch.matches(query: "maps", label: "Google Karten", package: "com.google.android.apps.maps"))
        #expect(!AppDrawerSearch.matches(query: "camera", label: "Settings", package: "com.android.settings"))
    }

    @Test func everyWordMustMatch() {
        #expect(AppDrawerSearch.matches(query: "goo map", label: "Google Maps", package: "com.google.android.apps.maps"))
        #expect(!AppDrawerSearch.matches(query: "goo mail", label: "Google Maps", package: "com.google.android.apps.maps"))
        #expect(AppDrawerSearch.terms(" Goo  MAP ") == ["goo", "map"])
    }

    @Test func precomputedKeyMatchesLikeTheQueryForm() {
        let key = AppDrawerSearch.key(label: "Café", package: "org.example.cafe")
        #expect(AppDrawerSearch.matches(terms: AppDrawerSearch.terms("CAFE"), key: key))
        #expect(AppDrawerSearch.matches(terms: [], key: key))
        #expect(!AppDrawerSearch.matches(terms: AppDrawerSearch.terms("tea"), key: key))
    }
}

@Suite struct AppDrawerGeometryTests {
    @Test func takesEightyBySeventyFivePercent() {
        let size = AppDrawerGeometry.size(for: CGRect(x: 0, y: 48, width: 1200, height: 800))
        #expect(size == CGSize(width: 960, height: 600))
    }

    @Test func capsAt1040By680() {
        #expect(AppDrawerGeometry.size(for: CGRect(x: 0, y: 48, width: 2560, height: 1392)) == CGSize(width: 1040, height: 680))
        // Stitch's 1440 x 852 desktop area.
        #expect(AppDrawerGeometry.size(for: CGRect(x: 0, y: 48, width: 1440, height: 852)) == CGSize(width: 1040, height: 639))
    }

    @Test func smallAreasKeepAUsableMinimumButNeverExceedTheArea() {
        #expect(AppDrawerGeometry.size(for: CGRect(x: 0, y: 0, width: 560, height: 420)) == CGSize(width: 480, height: 360))
        #expect(AppDrawerGeometry.size(for: CGRect(x: 0, y: 0, width: 400, height: 300)) == CGSize(width: 400, height: 300))
        #expect(AppDrawerGeometry.size(for: .zero) == .zero)
    }

    @Test func roundsDownToWholePoints() {
        let size = AppDrawerGeometry.size(for: CGRect(x: 0, y: 0, width: 1001, height: 703))
        #expect(size == CGSize(width: 800, height: 527))
    }
}
