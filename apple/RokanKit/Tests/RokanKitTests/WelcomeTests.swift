// Tests first-run language selection and import sources using the welcome page's model helpers.
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor struct WelcomeTests {
    @Test func languageFollowsSystemUntilPicked() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let snapshot = fixture.model.settings.snapshot
        #expect(snapshot.language == .system)
        let tags = snapshot.languages.map(\.tag)
        #expect(tags == ["zh-Hans", "en", "ja", "ko", "ru"])
        for current in tags {
            let (items, selected) = LanguagePicker.languageItems(snapshot, system: false, current: current)
            #expect(items.map(\.tag) == tags)
            #expect(selected == current)
        }
        var picked = snapshot
        picked.language = .tag(tag: "en")
        #expect(LanguagePicker.languageItems(picked, system: false, current: "zh-Hans").selected == "en")
        let page = LanguagePicker.languageItems(snapshot, system: true, current: "en")
        #expect(page.items.map(\.tag) == ["system"] + tags)
        #expect(page.selected == "system")
    }

    @Test func importRowsFollowTheProbe() async throws {
        let (fixture, stores) = try await Fixture.stores(.firstRun)
        defer { fixture.model.shutdown() }
        await stores.importer.begin()
        try await fixture.waitUntil { !stores.importer.snapshot.sources.isEmpty }
        let rows = WelcomeView.importSources(stores.importer.snapshot.sources)
        #expect(rows.map(\.kind) == [.sshConfig, .finalShell])
        #expect(rows.map(\.available) == [true, false])
        #expect(rows.map(WelcomeView.importLabel) == [
            L("ui-welcome-import-source", ["source": L("ui-welcome-import-ssh")]),
            L("ui-welcome-import-source", ["source": ImportModel.title(.finalShell)]),
        ])
    }

    @Test func importOpensWithTheSourceChosen() async throws {
        let (fixture, stores) = try await Fixture.stores(.firstRun)
        defer { fixture.model.shutdown() }
        let window = WindowState()
        window.openImporter(.finalShell)
        #expect(window.sheet == .importer)
        let chosen = ImportModel(importer: stores.importer, window: window, picker: PickerDouble(nil))
        await chosen.begin()
        #expect(chosen.kind == .finalShell)
        chosen.close()
        #expect(window.sheet == nil)
        window.openImporter()
        let plain = ImportModel(importer: stores.importer, window: window, picker: PickerDouble(nil))
        await plain.begin()
        #expect(window.sheet == .importer)
        #expect(plain.kind == .sshConfig)
        plain.close()
    }
}
