// swift-tools-version: 5.10
import PackageDescription

// The Rust packager stages these sources with a freshly generated local module and library.
let package = Package(
    name: "SillokNative",
    platforms: [.macOS(.v13)],
    targets: [
        .systemLibrary(name: "SillokCoreFFI"),
        .target(
            name: "Sillok",
            dependencies: ["SillokCoreFFI"],
            linkerSettings: [.linkedLibrary("sillok_mobile")]
        ),
        .testTarget(name: "SillokTests", dependencies: ["Sillok"])
    ]
)
