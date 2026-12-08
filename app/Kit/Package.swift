// swift-tools-version: 5.9
import PackageDescription

// Everything the menu bar app does that is not drawing: running the bundled
// offsite engine and holding what it reports. There is no sync logic here.
let package = Package(
    name: "OffsiteKit",
    platforms: [.macOS(.v14)],
    products: [.library(name: "OffsiteKit", targets: ["OffsiteKit"])],
    targets: [
        .target(name: "OffsiteKit"),
        .testTarget(name: "OffsiteKitTests", dependencies: ["OffsiteKit"]),
    ]
)
