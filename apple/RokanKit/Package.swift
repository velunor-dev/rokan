// swift-tools-version: 6.2
// Swift package for the app's models, views and terminal. Run scripts/build-rust.sh before resolution
// to generate RokanCore and its matching RokanFFI binary. RokanCore's linker settings supply the Rust
// archive's native dependencies beyond the implicit system libraries. Exit tests require Swift tools 6.2.
// Before standalone swift build -c release, run CONFIGURATION=Release ../scripts/build-rust.sh
// from this directory. The last generated bindings select mock support independently of SwiftPM.
// RokanViews is most of the app's Swift code and spends its time in SwiftUI, so releases build it for size. The
// terminal stays at -O.
import PackageDescription

let package = Package(
    name: "RokanKit",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "RokanCore", targets: ["RokanCore"]),
        .library(name: "RokanKit", targets: ["RokanKit"]),
        .library(name: "RokanViews", targets: ["RokanViews"]),
        .library(name: "RokanTerminal", targets: ["RokanTerminal"]),
    ],
    targets: [
        .binaryTarget(name: "RokanFFI", path: "../build/RokanFFI.xcframework"),
        .target(
            name: "RokanCore",
            dependencies: ["RokanFFI"],
            linkerSettings: [
                .linkedFramework("Security"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("IOKit"),
                .linkedLibrary("iconv"),
            ]
        ),
        .target(name: "RokanKit", dependencies: ["RokanCore", "RokanFFI"]),
        .target(name: "RokanTerminal", dependencies: ["RokanKit", "RokanCore", "RokanFFI"], resources: [.copy("Fonts")]),
        .target(
            name: "RokanViews",
            dependencies: ["RokanKit", "RokanCore", "RokanTerminal", "RokanFFI"],
            resources: [.copy("Resources/Distributions")],
            swiftSettings: [.unsafeFlags(["-Osize"], .when(configuration: .release))]
        ),
        .testTarget(
            name: "RokanKitTests",
            dependencies: ["RokanViews", "RokanTerminal", "RokanKit", "RokanCore", "RokanFFI"]
        ),
    ]
)
