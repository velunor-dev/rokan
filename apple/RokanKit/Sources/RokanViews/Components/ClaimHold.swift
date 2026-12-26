// Holds what the core reads for a view: while the view is there with a claim and its window is visible, and again after a
// lock. The core drops all claims when it locks, so a claim of an earlier lock is not given back. The topology has one
// claim for all, so its view names itself: one that takes the place of another claims before the other lets go.
import RokanKit
import SwiftUI

extension View {
    func latencyClaim(_ claim: LatencyClaim?) -> some View {
        modifier(ClaimHold(claim: claim) { $0.latency.claim($1) } release: { $0.latency.release($1) })
    }

    func topologyClaim() -> some View {
        modifier(TopologyHold())
    }
}

private struct TopologyHold: ViewModifier {
    @State private var owner = UUID()

    func body(content: Content) -> some View {
        content.modifier(ClaimHold(claim: owner) { $0.tunnels.claimTopology($1) } release: { $0.tunnels.releaseTopology($1) })
    }
}

private struct ClaimHold<Claim: Equatable>: ViewModifier {
    private struct Held: Equatable {
        let claim: Claim
        let lock: UInt64
    }

    let claim: Claim?
    let take: (AppModel, Claim) -> Void
    let release: (AppModel, Claim) -> Void
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @State private var held: Held?

    func body(content: Content) -> some View {
        content
            .onChange(of: claim.flatMap { window.visible ? Held(claim: $0, lock: app.lockGeneration) : nil }, initial: true) { _, next in
                hold(next)
            }
            .onDisappear { hold(nil) }
    }

    private func hold(_ next: Held?) {
        guard next != held else { return }
        if let held, held.lock == app.lockGeneration { release(app, held.claim) }
        if let next { take(app, next.claim) }
        held = next
    }
}
