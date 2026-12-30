import ConduitHelpers
import Foundation
import Testing

@Suite struct NewPictureTests {
    @Test(arguments: ["/Pictures/Screenshots/Screenshot_1.png", "/DCIM/Screenshots/a.jpg", "/DCIM/screenshot/a.png"])
    func aScreenshotIsCalledOne(_ path: String) {
        #expect(NewPicture.title(path: path) == "New screenshot")
    }

    @Test(arguments: ["/DCIM/Camera/IMG_1.jpg", "/DCIM/100ANDRO/DSC_1.jpg", "/DCIM/Camera/Screenshot_of_a_menu.jpg"])
    func everythingElseIsAPhoto(_ path: String) {
        #expect(NewPicture.title(path: path) == "New photo", "the folder decides, not the name")
    }

    @Test func aSavedPictureNeverReplacesAnother() {
        let folder = URL(fileURLWithPath: "/tmp/Conduit", isDirectory: true)
        func place(_ there: [String: UInt64]) -> NewPicture.Place {
            NewPicture.place(in: folder, name: "IMG_1.jpg", bytes: 70) { there[$0.lastPathComponent] }
        }
        #expect(place([:]) == .new(folder.appendingPathComponent("IMG_1.jpg")))
        #expect(place(["IMG_1.jpg": 5]) == .new(folder.appendingPathComponent("IMG_1 (2).jpg")), "another phone's IMG_1")
        #expect(place(["IMG_1.jpg": 70]) == .alreadyThere)
        #expect(place(["IMG_1.jpg": 5, "IMG_1 (2).jpg": 70]) == .alreadyThere)
    }

    @Test func theWholePictureFitsTheBox() {
        #expect(NewPicture.thumbnail(width: 4000, height: 3000) == CGSize(width: 176, height: 132))
        #expect(NewPicture.thumbnail(width: 1080, height: 2400) == CGSize(width: 70, height: 156))
        #expect(NewPicture.thumbnail(width: 100, height: 100) == CGSize(width: 156, height: 156))
    }

    @Test func aVeryLongOneStaysWideEnoughAndAMissingOneHasAPlace() {
        #expect(NewPicture.thumbnail(width: 1080, height: 20_000).width == 56)
        #expect(NewPicture.thumbnail(width: 0, height: 0) == CGSize(width: 128, height: 128))
    }
}
