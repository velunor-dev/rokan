@testable import Rokan
import RokanTerminal
import Testing

@MainActor struct ProbeTests {
    private func frame(_ total: Double, acquire: Double, layout: Double, raster: Double) -> FramePhases {
        FramePhases(start: 10, acquired: 10 + acquire, laidOut: 10 + acquire + layout, rasterized: 10 + acquire + layout + raster, committed: 10 + total)
    }

    private func close(_ a: Double, _ b: Double) -> Bool {
        abs(a - b) < 1e-9
    }

    @Test func printedCPUAgreesWithTheFullPrecisionIdleBudget() throws {
        #expect(Probe.cpuField(0.996) == "0.996")
        for value in [0.0, 0.996, 0.999999999, Double(1).nextDown, 1, Double(1).nextUp, 1.004] {
            let printed = try #require(Double(Probe.cpuField(value)))
            #expect((printed < 1) == (value < 1))
        }
    }

    @Test func roundingKeepsPassingDockSamplesBelowTheirBudgets() {
        #expect(Probe.cpuField(4.9996) == "4.9996")
        #expect(Probe.cpuField(5) == "5.000")
        #expect(Probe.metricField(99.96, digits: 1) == "99.96")
        #expect(Probe.metricField(100, digits: 1) == "100.0")
    }

    @Test func visibilityStaysValidWhileVisible() {
        var visibility = Probe.Visibility()
        visibility.begin()
        visibility.update(visible: true)
        visibility.update(visible: true)
        #expect(visibility.valid)
    }

    @Test func hiddenOnceVoidsTheRun() {
        var visibility = Probe.Visibility()
        visibility.begin()
        visibility.update(visible: true)
        visibility.update(visible: false)
        visibility.update(visible: true)
        #expect(!visibility.valid)
        visibility.begin()
        #expect(visibility.valid)
    }

    @Test func slowFramesAreTheP95Tail() throws {
        let frames = (1...20).map { index in
            let total = Double(index) / 1000
            return frame(total, acquire: total * 0.1, layout: total * 0.3, raster: total * 0.3)
        }
        let slow = try #require(Probe.slow(frames.shuffled()))
        #expect(close(slow.acquire, 0.00195))
        #expect(close(slow.layout, 0.00585))
        #expect(close(slow.raster, 0.00585))
        #expect(close(slow.commit, 0.00585))
        #expect(close(slow.acquire + slow.layout + slow.raster + slow.commit, 0.0195))
    }

    @Test func slowFramesIncludeTies() throws {
        var frames = (1...17).map { frame(Double($0) / 1000, acquire: 0, layout: 0, raster: 0) }
        frames.append(frame(0.02, acquire: 0.003, layout: 0, raster: 0))
        frames.append(frame(0.02, acquire: 0.006, layout: 0, raster: 0))
        frames.append(frame(0.02, acquire: 0.009, layout: 0, raster: 0))
        let slow = try #require(Probe.slow(frames))
        #expect(close(slow.acquire, 0.006))
        #expect(close(slow.commit, 0.014))
    }

    @Test func noFramesNoSlowPhases() {
        #expect(Probe.slow([]) == nil)
    }
}
