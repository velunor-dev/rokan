// The logo of a distribution by its ID, in its own color. What is not known gets a neutral icon if the caller has one.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct DistroLogo: View {
    static let images = Dictionary(uniqueKeysWithValues:
        (Bundle.module.urls(forResourcesWithExtension: "svg", subdirectory: "Distributions") ?? []).compactMap { url -> (String, NSImage)? in
            guard let image = NSImage(contentsOf: url) else { return nil }
            image.isTemplate = true
            return (url.deletingPathExtension().lastPathComponent, image)
        })

    static func name(_ id: String) -> String? {
        switch id {
        case "ubuntu", "debian", "centos", "almalinux", "fedora", "opensuse", "linuxmint", "windows": id
        case "rocky", "rockylinux": "rockylinux"
        case "rhel", "redhat": "redhat"
        case "opensuse-leap", "opensuse-tumbleweed": "opensuse"
        case "arch", "archlinux": "archlinux"
        case "alpine", "alpinelinux": "alpinelinux"
        default: nil
        }
    }

    static func color(_ name: String) -> ThemeColorName { ThemeColorName(rawValue: "distro_\(name)") ?? .icon }

    let id: String?
    let size: CGFloat
    var fallback: Icon?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if let name = id.flatMap(Self.name), let image = Self.images[name] {
            Image(nsImage: image).glyph(size).foregroundStyle(settings.theme.color(Self.color(name))).accessibilityLabel(name)
        } else if let fallback {
            Image(icon: fallback).glyph(size).foregroundStyle(settings.theme.color(.icon)).accessibilityHidden(true)
        }
    }
}
