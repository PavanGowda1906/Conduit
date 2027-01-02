import Testing
@testable import ConduitHelpers

@Suite struct MountFailureTests {
    /// The 2026-12-06 failure: webdav type missing from the kernel, NetFS returns EINVAL.
    @Test func missingWebdavFilesystemSaysRestart() {
        #expect(MountFailure.message(netfsStatus: 22, webdavRegistered: false) == "macOS can't show the phone in Finder right now. Restart the Mac")
        // Whatever NetFS returned, a missing file system type is the actionable cause.
        #expect(MountFailure.message(netfsStatus: 2, webdavRegistered: false) == "macOS can't show the phone in Finder right now. Restart the Mac")
    }

    @Test func otherFailuresKeepTheirStatus() {
        #expect(MountFailure.message(netfsStatus: 22, webdavRegistered: true) == "Finder couldn't open the phone (NetFS error 22)")
        #expect(MountFailure.message(netfsStatus: 80, webdavRegistered: true) == "Finder couldn't open the phone: macOS refused it. Try again")
        #expect(MountFailure.message(netfsStatus: 13, webdavRegistered: true) == "Finder couldn't open the phone: macOS refused it. Try again")
        #expect(MountFailure.message(netfsStatus: 60, webdavRegistered: true) == "Finder couldn't open the phone in time. Try again")
    }
}
