// swift-tools-version: 6.0
// Mirrors the Xcode target for `swift build`. Run scripts/build-rust-ffi.sh first.
import PackageDescription

let package = Package(
    name: "Conduit",
    platforms: [.macOS(.v13)],
    targets: [
        .systemLibrary(name: "conduit_ffiFFI", path: "ConduitFFI"),
        .executableTarget(
            name: "Conduit",
            dependencies: ["conduit_ffiFFI"],
            path: "Conduit",
            exclude: ["Info.plist"],
            linkerSettings: [
                .linkedFramework("NetFS"),
                .unsafeFlags(["-L", Context.packageDirectory + "/Libs", "-lconduit_ffi"]),
            ]
        ),
    ]
)
