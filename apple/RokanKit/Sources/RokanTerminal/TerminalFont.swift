// Terminal font and cell metrics. Fonts/ bundles JetBrains Mono 2.304 (Regular, Bold, Italic, Bold Italic) from the
// official JetBrains GitHub release v2.304, under the SIL Open Font License 1.1 (Fonts/OFL.txt, shipped alongside);
// TerminalFonts.register() adds them to this process once, on the main thread.
// Keep cell dimensions, baseline and decorations on the device pixel grid. Ascent is measured from the cell
// top to the aligned baseline.
import AppKit
import CoreText

@MainActor public enum TerminalFonts {
    private static var registered = false

    public static func register() {
        guard !registered else { return }
        registered = true
        for url in Bundle.module.urls(forResourcesWithExtension: "ttf", subdirectory: "Fonts") ?? [] {
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }
    }
}

public struct TerminalFont: @unchecked Sendable {
    static let bundled = "JetBrains Mono"

    public let family: String
    public let cellWidth: CGFloat
    public let cellHeight: CGFloat
    public let ascent: CGFloat
    let scale: CGFloat
    let baseline: CGFloat
    let lineWidth: CGFloat
    let underlineY: CGFloat
    let strikeY: CGFloat
    private let fonts: [CTFont]

    public init(family: String, size: CGFloat, scale: CGFloat) {
        let regular = Self.regular(family, size) ?? Self.regular(Self.bundled, size)
            ?? NSFont.monospacedSystemFont(ofSize: size, weight: .regular) as CTFont
        let styled = { (traits: CTFontSymbolicTraits) in
            CTFontCreateCopyWithSymbolicTraits(regular, 0, nil, traits, traits) ?? regular
        }
        fonts = [regular, styled(.traitBold), styled(.traitItalic), styled([.traitBold, .traitItalic])]
        self.family = CTFontCopyFamilyName(regular) as String
        self.scale = scale
        let pixel = { (value: CGFloat) in (value * scale).rounded() / scale }
        var glyph = CGGlyph(0)
        var m = UniChar(0x4D)
        CTFontGetGlyphsForCharacters(regular, &m, &glyph, 1)
        let advance = CTFontGetAdvancesForGlyphs(regular, .horizontal, &glyph, nil, 1)
        let fontAscent = CTFontGetAscent(regular)
        let fontDescent = CTFontGetDescent(regular)
        cellWidth = (advance * scale).rounded(.up) / scale
        cellHeight = ((fontAscent + fontDescent + CTFontGetLeading(regular)) * scale).rounded(.up) / scale
        baseline = pixel((cellHeight - fontAscent - fontDescent) / 2 + fontDescent)
        ascent = cellHeight - baseline
        lineWidth = max(1 / scale, pixel(CTFontGetUnderlineThickness(regular)))
        underlineY = max(0, pixel(baseline + CTFontGetUnderlinePosition(regular) - lineWidth / 2))
        strikeY = pixel(baseline + CTFontGetXHeight(regular) / 2 - lineWidth / 2)
    }

    public func font(bold: Bool, italic: Bool) -> CTFont {
        fonts[(bold ? 1 : 0) + (italic ? 2 : 0)]
    }

    private static func regular(_ family: String, _ size: CGFloat) -> CTFont? {
        let traits = [kCTFontSymbolicTrait: 0, kCTFontWeightTrait: 0] as CFDictionary
        let wanted = CTFontDescriptorCreateWithAttributes(
            [kCTFontFamilyNameAttribute: family, kCTFontTraitsAttribute: traits] as CFDictionary
        )
        let mandatory = NSSet(object: kCTFontFamilyNameAttribute) as CFSet
        guard let match = CTFontDescriptorCreateMatchingFontDescriptor(wanted, mandatory) else { return nil }
        return CTFontCreateWithFontDescriptor(match, size, nil)
    }
}
