// Shared spinner clock. Use common run-loop modes to keep animating during scrolling and tracking. Balance
// subscriptions so the last visible animation can stop the timer. A shot process captures one
// page, so its continuous spinner clocks can stay at the initial step while transitions finish.
// SecondClock ticks for the last time at its end. An end that has passed leaves it still. TimelineView does not draw the
// last date of a schedule that ends, so one more follows the end.
import Foundation
import Observation
import RokanKit
import SwiftUI

extension WindowState {
    var spinnerClock: SpinnerClock { motion == .unfocused ? .background : .shared }
}

@MainActor @Observable public final class SpinnerClock {
    public static let shared = SpinnerClock(interval: 1.0 / 12)
    static let background = SpinnerClock(interval: MotionPolicy.interval)
    private let interval: TimeInterval

    public private(set) var step = 0
    @ObservationIgnored private(set) var subscribers = 0
    @ObservationIgnored private var timer: Timer?

    private init(interval: TimeInterval) {
        self.interval = interval
    }

    public var timerCount: Int {
        timer == nil ? 0 : 1
    }

    func subscribe() {
        subscribers += 1
        if ShotMotion.active { return }
        guard timer == nil else { return }
        advance()
        let timer = Timer(timeInterval: interval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.advance() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    private func advance() {
        step = Int(ProcessInfo.processInfo.systemUptime * 12) % 12
    }

    func unsubscribe() {
        subscribers -= 1
        guard subscribers == 0 else { return }
        timer?.invalidate()
        timer = nil
    }
}

struct Seconds: TimelineSchedule {
    let end: Date

    func entries(from start: Date, mode: Mode) -> some Sequence<Date> {
        sequence(first: start) { $0 < end ? min($0 + 1, end) : $0 == end ? end + 1 : nil }
    }
}

struct SecondClock<Content: View>: View {
    var end = Date.distantFuture
    @ViewBuilder let content: (Date) -> Content
    #if canImport(RokanMock)
    @State private var start = Date.now
    #endif

    var body: some View {
        #if canImport(RokanMock)
        if ShotMotion.active { content(start) } else { ticking }
        #else
        ticking
        #endif
    }

    private var ticking: some View {
        TimelineView(Seconds(end: end)) { content($0.date) }
    }
}
