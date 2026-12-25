import ConduitHelpers
import CoreGraphics
import Testing

@Suite struct AppDrawerSearchTests {
    private func rank(_ query: String, _ label: String, _ package: String = "com.example.app") -> Int? {
        AppDrawerSearch.rank(AppSearchKey(label: label, package: package), terms: AppDrawerSearch.terms(query))
    }

    private func search(_ query: String, _ apps: [(String, String)], recent: [String] = []) -> [String] {
        AppDrawerSearch.search(apps, query: query, recent: recent, key: { AppSearchKey(label: $0.0, package: $0.1) }, package: \.1).map(\.0)
    }

    @Test func theNameComesBeforeThePackage() {
        #expect(rank("maps", "Maps") == 0)
        #expect(rank("maps", "Google Maps") == 1)
        #expect(rank("gm", "Google Maps") == 2)
        #expect(rank("map goo", "Google Maps") == 2, "the starts of its words, in any order")
        #expect(rank("ogle", "Google Maps") == 3)
        #expect(rank("maps", "Google Karten", "com.google.android.apps.maps") == 4)
        #expect(rank("camera", "Settings", "com.android.settings") == nil)
    }

    @Test func caseAccentsAndWidthDoNotMatter() {
        #expect(rank("SETT", "Settings") == 0)
        #expect(rank("cafe", "Café Menu") == 0 && rank("CAFÉ", "Cafe Menu") == 0)
        #expect(rank("menu", "Café-Menü") == 1)
        #expect(AppDrawerSearch.terms(" Goo  MAP ") == ["goo", "map"])
    }

    @Test func everyWordMustMatch() {
        #expect(rank("goo maps", "Karten", "com.google.android.apps.maps") == 4)
        #expect(rank("goo mail", "Google Maps", "com.google.android.apps.maps") == nil)
        #expect(rank("c", "Settings", "com.android.settings") == nil, "every package has a c")
    }

    @Test func theBestMatchIsFirst() {
        let apps = [("Camera", "com.vivo.camera"), ("Chrome", "com.android.chrome"), ("Music", "com.android.mediacenter"),
                    ("Paint", "com.example.camera.paint"), ("Video Camera", "com.example.video")]
        #expect(search("camera", apps) == ["Camera", "Video Camera", "Paint"])
        #expect(search("c", apps) == ["Camera", "Chrome", "Video Camera", "Music"])
        // The one opened last wins a tie, but no better match.
        #expect(search("c", apps, recent: ["com.android.chrome", "com.android.mediacenter"]) == ["Chrome", "Camera", "Video Camera", "Music"])
        #expect(search("  ", apps) == apps.map(\.0))
        #expect(search("tea", apps).isEmpty)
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
