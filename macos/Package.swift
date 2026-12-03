// swift-tools-version: 6.0
// Mirrors the Xcode target for `swift build` / `swift test`. Run scripts/build-rust-ffi.sh first.
import PackageDescription

let package = Package(
    name: "Conduit",
    platforms: [.macOS(.v13)],
    targets: [
        .systemLibrary(name: "conduit_ffiFFI", path: "ConduitFFI"),
        // Pure scrcpy config / argument building (no I/O), unit-tested by `swift test`.
        .target(name: "ConduitScrcpy", path: "Conduit/Scrcpy"),
        // Pure formatting / path helpers (no I/O), unit-tested by `swift test`.
        .target(name: "ConduitHelpers", path: "Conduit/Helpers"),
        .executableTarget(
            name: "Conduit",
            dependencies: ["conduit_ffiFFI", "ConduitScrcpy", "ConduitHelpers"],
            path: "Conduit",
            exclude: ["Info.plist", "Scrcpy", "Helpers"],
            resources: [.copy("Resources")],
            linkerSettings: [
                .linkedFramework("NetFS"),
                .unsafeFlags(["-L", Context.packageDirectory + "/Libs", "-lconduit_ffi"]),
            ]
        ),
        .testTarget(name: "ConduitScrcpyTests", dependencies: ["ConduitScrcpy"], path: "Tests/ConduitScrcpyTests"),
        .testTarget(name: "ConduitHelpersTests", dependencies: ["ConduitHelpers"], path: "Tests/ConduitHelpersTests",
                    resources: [.copy("Fixtures")]),
    ]
)
