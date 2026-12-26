// Tables retain the page cache for the snapshot they actually committed. An old cache can
// serve a previously drawn row, but cannot interpret an old index in a newer publication.

@MainActor public final class PagedRows<Row> {
    public let version: UInt64
    public let count: Int
    private let size: Int
    private let versions: [UInt64]
    private var blocks: [Int: [Row]] = [:]
    private var recent: [Int] = []
    weak var store: (any ModelStore)?
    private let read: (UInt32, UInt32) -> (UInt64, [Row])

    init(version: UInt64, count: UInt32, size: UInt32, blocks: [UInt64], previous: PagedRows<Row>?, read: @escaping (UInt32, UInt32) -> (UInt64, [Row])) {
        self.version = version
        self.count = Int(count)
        self.size = Int(size)
        versions = blocks
        self.read = read
        if let previous {
            previous.store = nil
            for number in previous.recent where versions.indices.contains(number) && versions[number] == previous.versions[number] {
                self.blocks[number] = previous.blocks[number]
                recent.append(number)
            }
        }
    }

    public func row(at index: Int) -> Row? {
        guard index >= 0, index < count else { return nil }
        return block(index / size)?[index % size]
    }

    private func block(_ number: Int) -> [Row]? {
        if let rows = blocks[number] {
            if recent.last != number {
                recent.removeAll { $0 == number }
                recent.append(number)
            }
            return rows
        }
        guard let store else { return nil }
        let (received, rows) = read(UInt32(number * size), UInt32(size))
        guard received == version else {
            store.refresh()
            return nil
        }
        blocks[number] = rows
        recent.append(number)
        if recent.count > 8 { blocks[recent.removeFirst()] = nil }
        return rows
    }

    public func prefix(_ limit: Int) -> ArraySlice<Row> {
        let end = min(count, limit)
        guard end > 0, let first = block(0) else { return [] }
        if end <= size { return first.prefix(end) }
        var result = first
        for offset in stride(from: size, to: end, by: size) {
            guard let next = block(offset / size) else { return [] }
            result.append(contentsOf: next.prefix(end - offset))
        }
        return result[...]
    }

    public var isEmpty: Bool { count == 0 }
    public var first: Row? { row(at: 0) }
}
