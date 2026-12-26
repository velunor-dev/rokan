import AppKit
import RokanCore
import RokanKit
import Testing

@MainActor struct ThemeTests {
    private func rgb(_ color: NSColor) -> [Int] {
        let srgb = color.usingColorSpace(.sRGB)!
        return [srgb.redComponent, srgb.greenComponent, srgb.blueComponent].map { Int(($0 * 255).rounded()) }
    }

    @Test func numericUsesTabularFigures() async throws {
        let fixture = try await Fixture.make(.userThemes)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let font = theme.font(.numeric)
        #expect(font.pointSize == theme.font(.body).pointSize)
        let widths = (0...9).map { (String($0) as NSString).size(withAttributes: [.font: font]).width }
        #expect(Set(widths).count == 1)
    }

    @Test func userThemeApplies() async throws {
        let fixture = try await Fixture.make(.userThemes)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        #expect(ThemeColorName.allCases.map(\.rawValue) == fixture.app.settings().theme().colors.map(\.name))
        try await settings.setTheme("alt")
        try await fixture.waitUntil { settings.snapshot.theme == "alt" }
        #expect(rgb(settings.theme.nsColor(.background)) == [0, 0, 0])
        #expect(rgb(settings.theme.nsColor(.toolbar)) == [38, 38, 39])
        #expect(abs(settings.theme.nsColor(.hairline).alphaComponent - 0.05) < 0.0001)
    }
}
