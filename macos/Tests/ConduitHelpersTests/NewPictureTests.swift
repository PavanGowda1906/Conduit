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
