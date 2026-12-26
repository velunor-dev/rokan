// The desktops of the hosts whose cards are visible. The core asks the hosts and holds the JPEG, this holds the decoded
// picture. A card keeps its picture until the next one is decoded, and at most one is decoded per host at a time. One
// that arrives for a picture the host no longer shows is dropped, and a picture goes as soon as the core has none for
// its host: with the page, the line, the preview or the lock.
//
// A picture is decoded no larger than its card. When the cards grow it is decoded again.
//
// What stands in place of a picture also follows the work on the agent, which changes no card, so it is asked again after
// every change of the monitor or the desktops.
// A host that has just come into view has no card yet, but can have something in place of the picture.
//
// The core reads the settings of a host as long as an owner names it in showSettings, and has none for a host that
// cannot be asked. takeFailure hands a message out once, so only a window that can show it may ask.
//
// The pictures show what is on somebody's screen: they stay in memory and out of logs and descriptions.
import CoreGraphics
import Foundation
import ImageIO
import Observation
import RokanCore

@MainActor @Observable public final class DesktopsStore {
    public typealias Decode = @Sendable (Data, Int) async -> CGImage?

    private struct Picture {
        let id: String
        let side: Int
        let image: CGImage?
    }

    public private(set) var cards: [String: DesktopCard] = [:]
    public private(set) var changes = 0
    private var pictures: [String: Picture] = [:]
    @ObservationIgnored private var decoding: Set<String> = []
    @ObservationIgnored private var side = 0
    private let model: any DesktopsProtocol
    private let decode: Decode

    public init(_ model: any DesktopsProtocol, bridge: Bridge, decode: @escaping Decode = DesktopsStore.thumbnail) {
        self.model = model
        self.decode = decode
        bridge.on([.desktops]) { [weak self] in self?.refresh() }
        bridge.on([.desktops, .monitor]) { [weak self] in self?.changes += 1 }
    }

    public func picture(_ host: String) -> CGImage? { pictures[host]?.image }

    public var any: Bool { !model.hosts().isEmpty }

    public func has(_ host: String) -> Bool { model.has(host: host) }

    public func settable(_ host: String) -> Bool { model.settable(host: host) }

    public func tile(_ card: DesktopCard?, row: HostRow) -> DesktopTile? {
        _ = changes
        return model.tile(card: card, row: row)
    }

    public func menu(_ host: String) -> [[MenuItem]] { model.menu(host: host) }

    public func show(_ hosts: [String], side: Int, by owner: String) {
        self.side = side
        model.show(owner: owner, hosts: hosts)
        refresh()
    }

    public func hide(by owner: String) {
        model.hide(owner: owner)
        refresh()
    }

    public func setMonitor(_ host: String, number: UInt32) {
        model.setMonitor(host: host, number: number)
    }

    public func showSettings(_ host: String?, by owner: String) {
        model.showSettings(owner: owner, host: host)
    }

    public func settings(_ host: String) -> DesktopSettings? {
        _ = changes
        return model.settings(host: host)
    }

    public func allowPreview(_ host: String, on: Bool) { model.allowPreview(host: host, on: on) }

    public func allowAi(_ host: String, on: Bool) { model.allowAi(host: host, on: on) }

    public func takeFailure() -> String? { model.takeFailure() }

    private func refresh() {
        let next = Dictionary(uniqueKeysWithValues: model.snapshot().map { ($0.host, $0) })
        if next != cards { cards = next }
        for host in pictures.keys where next[host]?.picture == nil { pictures[host] = nil }
        for host in next.keys { load(host) }
    }

    private func load(_ host: String) {
        guard !decoding.contains(host), let id = cards[host]?.picture?.id else { return }
        let side = side
        if let held = pictures[host], held.id == id, held.side >= side { return }
        guard let jpeg = model.picture(host: host, id: id) else { return }
        decoding.insert(host)
        Task { [decode] in
            let image = await decode(jpeg, side)
            decoding.remove(host)
            if cards[host]?.picture?.id == id { pictures[host] = Picture(id: id, side: side, image: image) }
            load(host)
        }
    }

    public nonisolated static func thumbnail(_ jpeg: Data, side: Int) async -> CGImage? {
        await Task.detached {
            CGImageSourceCreateWithData(jpeg as CFData, nil).flatMap {
                CGImageSourceCreateThumbnailAtIndex($0, 0, [
                    kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: side,
                    kCGImageSourceShouldCacheImmediately: true,
                ] as CFDictionary)
            }
        }.value
    }
}
