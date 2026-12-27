// Swift theme backed by Rust's ThemeSnapshot. Semantic color names must match Rust's keys. Colors use sRGB
// hex with separate alpha. Metrics already include the interface scale.
import AppKit
import RokanCore
import SwiftUI

public enum ThemeColorName: String, CaseIterable, Sendable {
    case terminal, background, panel, toolbar
    case panelRaised = "panel_raised"
    case field, control
    case hoverRow = "hover_row"
    case hoverButton = "hover_button"
    case selectionRow = "selection_row"
    case selectionNav = "selection_nav"
    case selectionSegment = "selection_segment"
    case textSelected = "text_selected"
    case hairline, separator, border, track
    case textTertiary = "text_tertiary"
    case textSecondary = "text_secondary"
    case text
    case textEmphasis = "text_emphasis"
    case textDisabled = "text_disabled"
    case icon
    case buttonPrimary = "button_primary"
    case statusOk = "status_ok"
    case statusWarn = "status_warn"
    case statusAlert = "status_alert"
    case statusInfo = "status_info"
    case textAlert = "text_alert"
    case chartBlue = "chart_blue"
    case chartTeal = "chart_teal"
    case data
    case distroAlpinelinux = "distro_alpinelinux"
    case distroArchlinux = "distro_archlinux"
    case distroCentos = "distro_centos"
    case distroDebian = "distro_debian"
    case distroFedora = "distro_fedora"
    case distroLinuxmint = "distro_linuxmint"
    case distroOpensuse = "distro_opensuse"
    case distroRedhat = "distro_redhat"
    case distroRockylinux = "distro_rockylinux"
    case distroUbuntu = "distro_ubuntu"
}

public enum TextRole: Sendable {
    case body, small, title, dialogTitle, searchInput, searchResult, mono, numeric, numericSmall, groupLabel
}

public struct Theme: Equatable, Sendable {
    public let metrics: Metrics
    package let motion: MotionTokens
    package let elevation: ElevationTokens
    private let colors: [String: NSColor]
    public let uiFamily: String?

    public init(_ snapshot: ThemeSnapshot) {
        metrics = snapshot.metrics
        motion = snapshot.motion
        elevation = snapshot.elevation
        if case .family(let name) = snapshot.fonts.ui { uiFamily = name } else { uiFamily = nil }
        colors = Dictionary(uniqueKeysWithValues: snapshot.colors.map { color in
            (color.name, Self.color(hex: color.hex, alpha: CGFloat(color.alpha)))
        })
    }

    public static func color(hex: String, alpha: CGFloat = 1) -> NSColor {
        let rgb = UInt32(hex.dropFirst(), radix: 16)!
        let channel = { (shift: UInt32) in CGFloat((rgb >> shift) & 0xFF) / 255 }
        return NSColor(srgbRed: channel(16), green: channel(8), blue: channel(0), alpha: alpha)
    }

    public func nsColor(_ name: ThemeColorName) -> NSColor {
        colors[name.rawValue]!
    }

    public func color(_ name: ThemeColorName) -> Color {
        Color(nsColor: nsColor(name))
    }

    public func font(_ role: TextRole, weight: NSFont.Weight = .regular) -> NSFont {
        switch role {
        case .body: Self.uiFont(family: uiFamily, size: CGFloat(metrics.body), weight: weight)
        case .small: Self.uiFont(family: uiFamily, size: CGFloat(metrics.caption), weight: weight)
        case .title: Self.uiFont(family: uiFamily, size: CGFloat(metrics.title), weight: .semibold)
        case .dialogTitle: Self.uiFont(family: uiFamily, size: CGFloat(metrics.dialogTitle), weight: .semibold)
        case .searchInput: Self.uiFont(family: uiFamily, size: CGFloat(metrics.searchInput), weight: weight)
        case .searchResult: Self.uiFont(family: uiFamily, size: CGFloat(metrics.searchResult), weight: weight)
        case .groupLabel: Self.uiFont(family: uiFamily, size: CGFloat(metrics.count), weight: .medium)
        case .numeric: Self.digits(CGFloat(metrics.body), weight: weight)
        case .numericSmall: Self.digits(CGFloat(metrics.caption), weight: weight)
        case .mono: NSFont.monospacedSystemFont(ofSize: CGFloat(metrics.body), weight: weight)
        }
    }

    package static func digits(_ size: CGFloat, weight: NSFont.Weight = .regular) -> NSFont {
        .monospacedDigitSystemFont(ofSize: size, weight: weight)
    }

    public static func uiFont(family: String?, size: CGFloat, weight: NSFont.Weight) -> NSFont {
        guard let family, let font = NSFontManager.shared.font(withFamily: family, traits: [], weight: weight >= .semibold ? 8 : 5, size: size)
        else { return NSFont.systemFont(ofSize: size, weight: weight) }
        return font
    }

    public func spacing(_ step: Int) -> CGFloat {
        CGFloat(metrics.spacing[min(step, metrics.spacing.count - 1)])
    }
}
