import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) final class AiPageTests {
    private let fixture: Fixture
    private let stores: Stores
    private let host: TestStatusHost
    private let window = WindowState()
    private var ai: AiStore { stores.ai }

    init() async throws {
        (fixture, stores) = try await Fixture.stores(.showcase)
        host = TestStatusHost()
        window.size = CGSize(width: 1440, height: 900)
    }

    isolated deinit {
        host.close()
        fixture.model.shutdown()
    }

    @Test static func keyboardReachesPageAndSections() {
        let pages = TopBar.pages(tabs: 0, transfers: 0, forwards: 0).map(\.value)
        #expect(pages.neighbour(of: .forwards, moving: .right) == .ai)
        let sections = AiStore.Section.allCases
        #expect(sections.neighbour(of: .keys, moving: .down, vertical: true) == .secrets)
        #expect(sections.neighbour(of: .secrets, moving: .down, vertical: true) == .calls)
        #expect(sections.neighbour(of: .calls, moving: .down, vertical: true) == .clients)
    }

    private static func aiPage() async throws -> (ShellScene, AiStore) {
        let scene = try await ShellScene.make(page: .ai)
        AX.enable(true)
        return (scene, scene.stores.ai)
    }

    @Test static func secretInspectorConcealsValuesWhenLeavingPage() async throws {
        let (scene, ai) = try await aiPage()
        defer { AX.enable(false); scene.close() }
        try await scene.until { ai.secrets.count == 3 && AX.find("ai-secrets", in: scene.frame) != nil }
        AX.press(try #require(AX.find("ai-secrets", in: scene.frame)))
        let name = try #require(ai.selectedSecret?.vars.first)
        let show = "ai-secret-show-" + name
        try await scene.until { AX.find(show, in: scene.frame) != nil }
        #expect(ai.visibleValue(name) == nil)
        AX.press(try #require(AX.find(show, in: scene.frame)))
        try await scene.until { ai.visibleValue(name) != nil }
        try await scene.until { AX.texts(in: scene.frame).contains("Status checks") }
        let texts = AX.texts(in: scene.frame)
        #expect(texts.contains(L("ui-ai-secret-grant-note")))
        #expect(texts.contains(Tier.full.permission) && texts.contains(Tier.readOnly.permission))
        let key = try #require(ai.keys.first { $0.name == "Status checks" })
        ai.edit(key)
        await ai.saveKey(ticket: ai.presentation, id: key.id, name: key.name, tier: key.tier, scope: key.scope, expiresAt: 1, secretIds: key.secretIds)?.value
        try await scene.until { !AX.texts(in: scene.frame).contains(key.name) }
        #expect(ai.selectedSecret?.keyCount == 1 && AX.texts(in: scene.frame).contains("Claude Code"))
        await ai.revoke(try #require(ai.keys.first { $0.name == "Claude Code" }), using: AnsweringConfirmer(true))
        try await scene.until { !AX.texts(in: scene.frame).contains("Claude Code") }
        #expect(ai.selectedSecret?.keyCount == 0)
        scene.fixture.model.page = .overview
        try await scene.until { ai.visibleValue(name) == nil }
    }

    @Test func platformOnlyKeyFormSavesAndCanRemoveLastGrant() async throws {
        await ai.reload()
        let id = try #require(ai.secrets.first?.id)
        host.window.setContentSize(NSSize(width: 820, height: 880))
        func mount(_ key: AccessKeyRow?) {
            ai.edit(key)
            host.present(NSHostingView(rootView: AiKeyForm(key: key)
                .environment(ai).environment(stores.hosts).environment(fixture.model.settings).environment(window)))
        }
        mount(nil)
        try await fixture.waitUntil { host.element("ai-name") != nil }
        let fields = try #require(host.window.contentView).testDescendants.compactMap { $0 as? NSTextField }
        let input = try #require(fields.last { $0.isEditable })
        input.stringValue = "local"
        input.delegate?.controlTextDidChange?(Notification(name: NSControl.textDidChangeNotification, object: input))
        #expect(!AX.enabled(try #require(host.element("ai-save"))))
        try host.press("ai-grant-" + id)
        try await fixture.waitUntil { host.element("ai-save").map(AX.enabled) == true }
        #expect(host.texts.contains(L("ui-ai-secret-grant-note")))
        try host.press("ai-save")
        try await fixture.waitUntil { ai.created != nil && !ai.saving }
        let key = try #require(ai.created?.row)
        #expect(key.secretIds == [id] && key.scope == .connections(ids: []))
        mount(key)
        try host.press("ai-grant-" + id)
        try host.press("ai-save")
        try await fixture.waitUntil { ai.sheet == nil && !ai.saving }
        #expect(ai.selected?.secretIds == [])
    }

    @Test static func deletionListsBothPermissionsEvenForMatchingKeyNames() async throws {
        let fixture = try await Fixture.make(.showcase)
        let host = TestStatusHost()
        defer { host.close(); fixture.model.shutdown() }
        let grants = [SecretGrant(name: "ops", tier: .readOnly), SecretGrant(name: "ops", tier: .full)]
        let dialog = ConfirmDialog(title: SecretLabels.deleteTitle("edge"), description: L("ui-ai-secret-delete-note"),
                                   action: L("ui-ai-secret-delete"), danger: true,
                                   detail: AnyView(SecretGrantList(grants: grants)), cancel: {}, confirm: {})
        host.window.setContentSize(NSSize(width: 448, height: 320))
        host.present(NSHostingView(rootView: dialog.environment(fixture.model.settings)))
        try await fixture.waitUntil { host.texts.contains(Tier.full.permission) }
        #expect(host.texts.contains(Tier.readOnly.permission))
        #expect(host.texts.filter { $0 == "ops" }.count >= 2)
        #expect(dialog.cancelShortcut == .defaultAction)
    }

    @Test func secretEditorHeightTracksVariableRows() async throws {
        await ai.editSecret()
        let draft = try #require(ai.secretDraft)
        host.window.setContentSize(NSSize(width: 820, height: 880))
        let view = NSHostingView(rootView: AiSecretForm(draft: draft).dropdownHost()
            .environment(ai).environment(fixture.model.settings))
        host.present(view)
        let initial = view.fittingSize.height
        try host.press("ai-secret-platform")
        try await fixture.waitUntil { host.element("ai-platform-aws") != nil }
        try host.press("ai-platform-aws")
        try await fixture.waitUntil { draft.platform == .aws }
        draft.addField()
        try await fixture.waitUntil { view.fittingSize.height != initial }
        let twoRows = view.fittingSize.height
        draft.removeField(try #require(draft.fields.last))
        try await fixture.waitUntil { view.fittingSize.height < twoRows }
    }

    @Test static func savedImportShowsTrashAction() async throws {
        let (scene, ai) = try await aiPage()
        defer { AX.enable(false); scene.close() }
        ai.section = .secrets
        try await scene.until { !ai.secrets.isEmpty }
        await ai.importSecret(using: PickerDouble("fixture.txt"))
        ai.acceptImport()
        ai.secretDraft?.name = "production"
        if let draft = ai.secretDraft { await ai.saveSecret(draft)?.value }
        try await scene.until { AX.find("ai-secret-trash", in: scene.frame) != nil }
        #expect(AX.texts(in: scene.frame).contains(SecretLabels.plainText + " · fixture.txt"))
    }

    @Test static func keyScopeSummarizesDescendantsAndDisplaysEditedPaths() async throws {
        let (scene, ai) = try await aiPage()
        defer { AX.enable(false); scene.close() }
        try await scene.until { !ai.keys.isEmpty }
        let original = try #require(ai.keys.first)
        var key = original
        let names = AiNames(scene.stores.hosts)
        let production = Fixture.Showcase.production
        let databases = Fixture.Showcase.databases
        key.scope = .groups(ids: [production])
        let members = names.members(key.scope)
        #expect(members.count == 10 && members == names.members(.groups(ids: [production, databases])))
        #expect(names.summary(key) == "Production · Hosts 10")
        #expect(members.runWarning == L("ui-ai-run"))
        key.scope = .groups(ids: [databases])
        #expect(names.summary(key) == "Production / Databases · Hosts 5 · root")
        #expect(names.members(key.scope).runWarning == L("ui-ai-run-as", ["user": "root"]))
        key.scope = .connections(ids: Array(Fixture.Showcase.hosts.prefix(3)))
        #expect(names.summary(key) == "db-1 +2 · root")
        #expect(keyValidity(key: key).text == L("ui-ai-never"))
        let nextYear = Date.now.addingTimeInterval(366 * 86400)
        key.expiresAt = Int64(nextYear.timeIntervalSince1970)
        let date = nextYear.formatted(Date.ISO8601FormatStyle(timeZone: .current).year().month().day())
        #expect(keyValidity(key: key).text == L("ui-ai-expires-on", ["date": date]))
        key.expiresAt = 1
        #expect(keyValidity(key: key).text == L("ui-ai-expired"))

        let long = String(repeating: "Archives ", count: 6) + "2026"
        let empty = try await scene.stores.hosts.createGroup(parent: Fixture.Showcase.production, name: long).get()
        ai.edit(original)
        await ai.saveKey(ticket: ai.presentation, id: original.id, name: original.name, tier: .readOnly, scope: .groups(ids: [Fixture.Showcase.databases, empty]),
                        expiresAt: nil, secretIds: original.secretIds)?.value
        let edited = try #require(ai.keys.first { $0.id == original.id })
        #expect(edited.tier == .readOnly && ai.sheet == nil, "Saving the group scope closes the editor")
        let editedNames = AiNames(scene.stores.hosts)
        #expect(editedNames.members(.groups(ids: [empty])).isEmpty)
        #expect(Set(editedNames.scope(edited)) == ["Production / Databases", "Production / " + long])
        try await scene.until { AX.find("ai-scope-group-\(empty)", in: scene.frame) != nil }
        let label = try #require(AX.find("ai-scope-group-\(empty)", in: scene.frame))
        #expect([AX.name(label), AX.value(label)].contains("Production / " + long))
    }

    @Test func keyExpiryPreservesTheOriginalTimestampAndOffersPresets() async throws {
        await ai.reload()
        var key = try #require(ai.keys.first)
        let original = Int64(Date.now.timeIntervalSince1970) + 90001
        key.expiresAt = original
        func mount() {
            ai.edit(key)
            let view = NSHostingView(rootView: AiKeyForm(key: key).dropdownHost()
                .environment(ai).environment(stores.hosts).environment(fixture.model.settings).environment(window))
            host.present(view)
        }
        host.window.setContentSize(NSSize(width: 820, height: 720))
        func save() async throws {
            try host.press("ai-save")
            try await fixture.waitUntil(seconds: 8) { ai.sheet == nil && !ai.saving }
        }
        func pick(_ preset: String) async throws {
            try host.press("ai-expiry")
            let id = "ai-expiry-" + preset
            try await fixture.waitUntil(seconds: 8) { host.element(id) != nil }
            if preset == "7" {
                for option in ["30", "90", "never", "custom"] { #expect(host.element("ai-expiry-" + option) != nil) }
            }
            try host.press(id)
        }
        mount()
        try await save()
        #expect(ai.selected?.expiresAt == original)
        mount()
        try await pick("7")
        try await fixture.waitUntil(seconds: 8) { host.element("ai-expiry-7") == nil }
        try await save()
        let stamp = try #require(ai.selected?.expiresAt)
        let expected = try #require(Calendar.current.date(byAdding: .day, value: 7, to: .now))
        #expect(abs(Double(stamp) - expected.timeIntervalSince1970) < 10)
        func customDate() async throws {
            mount()
            try await pick("custom")
            try await fixture.waitUntil { host.element("ai-date") != nil }
        }
        try await customDate()
        try await pick("never")
        try await fixture.waitUntil { host.element("ai-date") == nil }
        try await save()
        #expect(ai.selected?.expiresAt == nil)
        key.expiresAt = nil
        try await customDate()
        try await save()
        #expect(try #require(ai.selected?.expiresAt) > Int64(Date.now.timeIntervalSince1970))
        #expect(AiKeyForm.customExpiration(.now) == nil && AiKeyForm.customExpiration(.distantPast) == nil)
    }

    @Test func anInvalidPortOnlyAllowsTurningTheServerOff() async throws {
        host.present(NSHostingView(rootView: AiSettings().environment(ai).environment(fixture.model).environment(fixture.model.settings)))
        func type(_ port: String) throws {
            let field = try #require(host.window.contentView?.testDescendants.compactMap { $0 as? NSTextField }.first { $0.isEditable })
            #expect(host.window.makeFirstResponder(field))
            let editor = try #require(field.currentEditor() as? NSTextView)
            editor.insertText(port, replacementRange: NSRange(location: 0, length: editor.string.utf16.count))
        }
        func switchable() -> Bool? { host.element("settings-ai-mcp").map(AX.enabled) }
        await ai.configureMcp(false, port: 8080)
        try await fixture.waitUntil { host.element("settings-ai-port").map(AX.value) == "8080" && switchable() == true }
        try type("65536")
        try await fixture.waitUntil { switchable() == false }
        await ai.configureMcp(true, port: 8080)
        try await fixture.waitUntil { switchable() == true }
        try host.press("settings-ai-mcp")
        try await fixture.waitUntil { !ai.servers.mcpEnabled }
        #expect(ai.servers.mcpPort == 8080)
        try type("8081")
        try await fixture.waitUntil { switchable() == true }
        try host.press("settings-ai-mcp")
        try await fixture.waitUntil { ai.servers.mcpEnabled }
        #expect(ai.servers.mcpPort == 8081)
    }

    @Test static func settingsOpenAIWithScopedKeyActionsAndStatus() async throws {
        let scene = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        scene.fixture.model.page = .settings
        try await scene.until { AX.find("settings-ai", in: scene.frame) != nil }
        AX.press(try #require(AX.find("settings-ai", in: scene.frame)))
        try await scene.until { AX.find("settings-ai-open", in: scene.frame) != nil }
        #expect(AX.find("settings-ai-mcp", in: scene.frame) != nil && AX.find("settings-ai-cli", in: scene.frame) != nil)
        try await scene.until { AX.find("settings-ai-port", in: scene.frame).map(AX.value) == "47181" }
        AX.press(try #require(AX.find("settings-ai-open", in: scene.frame)))
        try await scene.until { scene.fixture.model.page == .ai }

        let ai = scene.stores.ai
        try await scene.until { ai.keys.count == 4 && AX.find("ai-edit-" + ai.keys[0].id, in: scene.frame) != nil }
        let selected = try #require(AX.find("ai-key-" + ai.keys[0].id, in: scene.frame))
        #expect(AX.name(selected).contains("rk_Q7m2Xa9c"), "Opening AI from Settings selects the first key")
        let next = ai.keys[1].id
        #expect(AX.find("ai-revoke-" + next, in: scene.frame) == nil)
        let status = try #require(AX.find("ai-status", in: scene.frame))
        let today = ai.history.filter { Calendar.current.isDateInToday(Date(timeIntervalSince1970: Double($0.at))) }
        #expect(AX.value(status) == "Access keys 3 · Calls today \(today.count)", "AI status reflects the active page")
        ai.selection = next
        try await scene.until { AX.find("ai-revoke-" + next, in: scene.frame) != nil }
        #expect(AX.find("ai-edit-" + ai.keys[0].id, in: scene.frame) == nil)
        scene.fixture.model.page = .overview
        try await scene.until { AX.find("ai-status", in: scene.frame) == nil }
    }

    private static func form(_ tier: Tier, _ desktop: DesktopTier) async throws -> StoreScene {
        let s = try await StoreScene.make()
        let ai = s.stores.ai
        await ai.reload()
        var key = try #require(ai.keys.first)
        (key.tier, key.desktop) = (tier, desktop)
        ai.edit(key)
        s.show(AiKeyForm(key: key).environment(ai))
        try await s.until { s.element("ai-desktop-view") != nil }
        return s
    }

    @Test static func controlIsDisabledForReadOnlyKeys() async throws {
        #expect(AiPage.desktops(.full).allSatisfy { $0.enabled && $0.help == nil })
        #expect(AiPage.desktops(.readOnly).map(\.enabled) == [true, true, false])
        #expect(AiPage.desktops(.readOnly).last?.help == L("ai-desktop-needs-run"))
        let s = try await form(.full, .control)
        defer { s.close() }
        #expect(AX.texts(in: s.frame).contains(desktopNote(desktop: .control)))
        try await s.press("ai-read")
        try await s.until { s.element("ai-desktop-control").map(AX.enabled) == false }
        #expect(AX.texts(in: s.frame).contains(desktopNote(desktop: .view)))
        try await s.press("ai-run")
        try await s.until { s.element("ai-desktop-control").map(AX.enabled) == true }
        #expect(AX.texts(in: s.frame).contains(desktopNote(desktop: .view)))
        try await s.press("ai-save")
        try await s.until { s.stores.ai.sheet == nil && !s.stores.ai.saving }
        #expect(s.stores.ai.selected?.desktop == .view)
    }

    @Test(arguments: [DesktopTier.none, .view, .control]) static func theWarningFollowsTheTier(desktop: DesktopTier) async throws {
        let s = try await form(.full, desktop)
        defer { s.close() }
        let texts = AX.texts(in: s.frame)
        #expect(texts.contains(desktopNote(desktop: desktop)))
        #expect([L("ai-desktop-warning"), L("ai-desktop-hosts-note")].map(texts.contains) == Array(repeating: desktop != .none, count: 2))
    }

    @Test static func aSmallWindowKeepsTheButtonsOfTheForm() async throws {
        let s = try await form(.full, .control)
        defer { s.close() }
        s.window.size = CGSize(width: 960, height: 520)
        s.frame.setContentSize(s.window.size)
        try await s.until { s.element("ai-save").map { s.frame.frame.contains(AX.frame($0)) } == true }
        #expect(s.frame.frame.contains(AX.frame(try #require(s.element("dialog-close")))))
    }

    @Test(arguments: [(Tier.readOnly, DesktopTier.none, 1), (.full, .view, 3), (.full, .control, 4)])
    static func detailsListWhatIsAllowed(tier: Tier, desktop: DesktopTier, allowed: Int) async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let ai = s.stores.ai
        await ai.reload()
        let key = try #require(ai.keys.first)
        ai.edit(key)
        await ai.saveKey(ticket: ai.presentation, id: key.id, name: key.name, tier: tier, desktop: desktop, scope: key.scope, expiresAt: nil)?.value
        s.show(AiInspector().environment(ai))
        try await s.until { s.element("ai-detail-desktop") != nil }
        #expect(AX.texts(in: s.frame).contains { $0.contains(desktopLabel(desktop: desktop)) })
        let abilities = keyAbilities(tier: tier, desktop: desktop)
        #expect(abilities.count { $0.allowed } == allowed)
        for ability in abilities {
            let line = try #require(AX.all(in: s.frame).first { (AX.name($0) + AX.value($0)).contains(ability.text) })
            #expect((AX.name(line) + AX.value(line)).contains(L("ai-desktop-none")) == !ability.allowed)
        }
    }

    @Test static func clockAndListeningState() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .current
        let today = calendar.date(bySettingHour: 13, minute: 58, second: 14, of: .now)!
        func stamp(_ days: Int) -> Int64 { Int64(calendar.date(byAdding: .day, value: days, to: today)!.timeIntervalSince1970) }
        #expect(AiCalls.time(stamp(0)) == "13:58:14" && AiCalls.time(stamp(-1)) == "yesterday 13:58")
        let earlier = calendar.dateComponents([.year, .month, .day], from: Date(timeIntervalSince1970: TimeInterval(stamp(-2))))
        let day = String(format: "%02d-%02d", earlier.month!, earlier.day!)
        let year = calendar.component(.year, from: .now)
        #expect(AiCalls.time(stamp(-2)) == (earlier.year == year ? day : "\(earlier.year!)-\(day)") + " 13:58")
        let lastYear = calendar.date(from: DateComponents(year: year - 1, month: 3, day: 7, hour: 13, minute: 58))!
        #expect(AiCalls.time(Int64(lastYear.timeIntervalSince1970)) == "\(year - 1)-03-07 13:58")
        var state = ServersSnapshot(mcpEnabled: false, mcpPort: 47181, mcpAddress: "", mcpListening: true, cliEnabled: false,
                                    socketListening: false, lastError: nil)
        #expect(state.mcpState == .offline)
        state.mcpEnabled = true
        #expect(state.mcpState == .ok)
        state.mcpListening = false
        state.lastError = "Port in use"
        #expect(state.mcpState == .alert)
    }

    @Test static func sidebarAndPermissionNames() async throws {
        await #expect(processExitsWith: .success) { @MainActor in
            let (scene, _) = try await AiPageTests.aiPage()
            defer { AX.enable(false); scene.close() }
            try await scene.fixture.speaking("zh-Hans") {
                try await scene.until { AX.find("ai-keys", in: scene.frame).map(AX.name) == "访问密钥" }
                let names = ["ai-keys", "ai-secrets", "ai-calls", "ai-clients"].map { AX.find($0, in: scene.frame).map(AX.name) }
                #expect(names == ["访问密钥", "平台密钥", "调用记录", "客户端配置"])
                #expect(AiPage.tiers.map(\.title) == ["只读", "执行命令"])
                AX.press(try #require(AX.find("ai-clients", in: scene.frame)))
                try await scene.until { AX.find("ai-install-cli", in: scene.frame) != nil }
                AX.press(try #require(AX.find("ai-calls", in: scene.frame)))
                try await scene.until { AX.find("ai-filter-result", in: scene.frame) != nil }
                try await scene.until { !scene.stores.ai.history.isEmpty }
                let denied = try #require(scene.stores.ai.history.first { $0.result == .denied })
                try await scene.until {
                    let label = AX.find("ai-call-" + denied.id, in: scene.frame).map(AX.name) ?? ""
                    return label.contains("执行命令") && label.contains("uptime") && label.contains("已拒绝") && !label.contains("已拒绝 ·")
                }
            }
        }
    }
}
