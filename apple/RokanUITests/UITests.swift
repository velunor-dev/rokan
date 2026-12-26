// XCUITest drives host key confirmation and local terminals on Debug mocks. The runner needs Accessibility
// permission. This target cannot import Fixture, so keep the host identifier aligned with Fixture.Showcase.
// Use digits for text and try both bracket forms for shortcuts because input methods can compose letters
// or use full-width punctuation. Keyboard navigation affects Cancel focus, so check that Return cannot trust.
import XCTest

final class UITests: XCTestCase {
    private let firstHost = "host-5c020000-0000-4000-8000-000000000000"

    @MainActor private func launch(_ arguments: [String]) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = arguments
        app.launch()
        return app
    }

    @MainActor private func element(_ app: XCUIApplication, _ id: String) -> XCUIElement {
        app.descendants(matching: .any)[id]
    }

    @MainActor private func wait(_ element: XCUIElement, _ format: String, _ argument: String) {
        expectation(for: NSPredicate(format: format, argument), evaluatedWith: element)
        waitForExpectations(timeout: 10)
    }

    @MainActor private func terminals(_ app: XCUIApplication) -> XCUIElementQuery {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'terminal-'"))
    }

    @MainActor private func tabs(_ app: XCUIApplication) -> XCUIElementQuery {
        app.buttons.matching(
            NSPredicate(format: "identifier BEGINSWITH 'tab-' AND NOT identifier BEGINSWITH 'tab-close-' AND identifier != 'tab-new'")
        )
    }

    @MainActor func testConnectThroughHostKeyPrompt() {
        let app = launch(["-RokanMock", "showcase", "-RokanMockPrompt", "host-key"])
        defer { app.terminate() }
        let host = element(app, firstHost)
        XCTAssertTrue(host.waitForExistence(timeout: 10))
        host.doubleClick()

        let prompt = element(app, "sheet-prompt")
        XCTAssertTrue(prompt.waitForExistence(timeout: 10))
        let trust = element(app, "prompt-trust")
        XCTAssertTrue(trust.exists)
        app.typeKey(.return, modifierFlags: [])
        XCTAssertFalse(prompt.waitForNonExistence(timeout: 2))
        XCTAssertTrue(trust.exists)
        trust.click()
        XCTAssertTrue(prompt.waitForNonExistence(timeout: 10))

        let terminal = terminals(app).firstMatch
        XCTAssertTrue(terminal.waitForExistence(timeout: 10))
        XCTAssertTrue(element(app, "nav-terminal").isSelected)
        app.typeText("123")
        wait(terminal, "value CONTAINS %@", "123")
        let row = element(app, "sidebar-\(firstHost)")
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        XCTAssertTrue(row.isSelected)
    }

    @MainActor func testLocalTerminalTabsAndSplits() throws {
        let app = launch(["-RokanMock", "populated"])
        defer { app.terminate() }
        let terminals = terminals(app)
        let tabs = tabs(app)
        let paneCloses = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'pane-close-'"))
        let value = { (id: String) in app.descendants(matching: .any)[id].value as? String ?? "" }
        let shows = { (id: String, text: String) in
            self.expectation(for: NSPredicate(format: "value CONTAINS %@", text), evaluatedWith: app.descendants(matching: .any)[id])
            self.waitForExpectations(timeout: 5)
        }

        let local = app.buttons["topbar-local-terminal"]
        XCTAssertTrue(local.waitForExistence(timeout: 10))
        local.click()
        XCTAssertTrue(terminals.firstMatch.waitForExistence(timeout: 5))
        XCTAssertEqual(tabs.count, 1)
        let first = terminals.firstMatch.identifier
        app.typeText("42")
        shows(first, "42")

        app.typeKey("d", modifierFlags: .command)
        XCTAssertTrue(paneCloses.element(boundBy: 1).waitForExistence(timeout: 5))
        XCTAssertEqual(paneCloses.count, 2)
        let second = try XCTUnwrap((0..<terminals.count).map { terminals.element(boundBy: $0).identifier }.first { $0 != first })
        let before = value(second)
        app.typeKey("]", modifierFlags: .command)
        app.typeKey("】", modifierFlags: .command)
        app.typeText("7")
        shows(first, "427")
        XCTAssertEqual(value(second), before)

        app.typeKey("t", modifierFlags: .command)
        XCTAssertTrue(tabs.element(boundBy: 1).waitForExistence(timeout: 5))
        XCTAssertTrue(app.descendants(matching: .any)[first].waitForNonExistence(timeout: 5))
        app.typeKey(.tab, modifierFlags: .control)
        XCTAssertTrue(app.descendants(matching: .any)[first].waitForExistence(timeout: 5))
        app.typeText("9")
        shows(first, "4279")
        XCTAssertEqual(value(second), before)

        app.buttons["pane-close-\(second.dropFirst("terminal-".count))"].click()
        XCTAssertTrue(app.descendants(matching: .any)[second].waitForNonExistence(timeout: 5))
        XCTAssertEqual(paneCloses.count, 0)
        app.typeKey("w", modifierFlags: .command)
        XCTAssertTrue(tabs.element(boundBy: 1).waitForNonExistence(timeout: 5))
        app.typeKey("w", modifierFlags: .command)
        XCTAssertTrue(app.staticTexts["empty-terminal"].waitForExistence(timeout: 5))
    }
}

final class CloudAccountUITests: XCTestCase {
    @MainActor func testExpiredAccount() {
        let app = XCUIApplication()
        app.launchArguments = ["-RokanMock", "populated", "-RokanCloudSample", "expired"]
        app.launch()
        XCTAssertTrue(app.buttons["cloud-relogin"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["test@example.invalid"].exists)
        XCTAssertFalse(app.buttons["cloud-backup-now"].isEnabled)
    }
}

final class RestorePreviewUITests: XCTestCase {
    @MainActor func testCompareAndCancel() {
        let app = XCUIApplication()
        app.launchArguments = ["-RokanMock", "populated", "-RokanCloudSample", "preview"]
        app.launch()
        XCTAssertTrue(app.buttons["restore-preview"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["12"].exists)
        XCTAssertTrue(app.staticTexts["9"].exists)
        app.buttons["restore-preview"].click()
        XCTAssertTrue(app.buttons["restore-confirm"].waitForExistence(timeout: 5))
        app.buttons["restore-cancel"].click()
        XCTAssertTrue(app.buttons["cloud-account-action"].waitForExistence(timeout: 5))
    }
}
