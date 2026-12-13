import Foundation

// The server's chat list (docs/app-protocol.md, Chat list) and the views the
// app derives from it without reordering it.

extension KitChatList {
    /// No chats yet: before the first snapshot.
    public static let empty = KitChatList(master: nil, sections: [])

    /// With the rows `hidden` names gone: a shown row beneath hidden ones
    /// moves up beneath its nearest shown manager row, depth 0 when none, its
    /// `elsewhere` read again against that row's chat's project, else the
    /// section's (`project` names a chat's). A moved row goes, with the rows
    /// beneath it, when its chat has a shown row with no hidden row above it,
    /// or an earlier moved row. Sections stay; nothing moves past another.
    public func hiding(_ hidden: (String) -> Bool, project: (String) -> String?) -> KitChatList {
        let rows = sections.flatMap(\.rows)
        guard rows.contains(where: { hidden($0.topic) }) else { return self }
        // Chats with a shown row beneath no hidden one.
        var placed: Set<String> = []
        for section in sections {
            var above: [(depth: UInt32, hidden: Bool)] = []
            for row in section.rows {
                while let last = above.last, last.depth >= row.depth { above.removeLast() }
                let gone = hidden(row.topic)
                if !gone && !above.contains(where: \.hidden) { placed.insert(row.topic) }
                above.append((row.depth, gone || above.contains(where: \.hidden)))
            }
        }
        var moved: Set<String> = []
        var kept = self
        for index in sections.indices {
            struct Above {
                var depth: UInt32
                var hidden: Bool
                var dropped: Bool
                /// Its depth as shown, and its chat, when it shows.
                var shown: (depth: UInt32, topic: String)?
            }
            var above: [Above] = []
            var out: [KitListRow] = []
            for row in sections[index].rows {
                while let last = above.last, last.depth >= row.depth { above.removeLast() }
                if above.last?.dropped == true {
                    above.append(Above(depth: row.depth, hidden: true, dropped: true))
                    continue
                }
                if hidden(row.topic) {
                    above.append(Above(depth: row.depth, hidden: true, dropped: false))
                    continue
                }
                let anchor = above.last { $0.shown != nil }?.shown
                var shown = row
                shown.depth = anchor.map { Swift.min($0.depth + 1, UInt32(Tree.deepest)) } ?? 0
                if above.contains(where: \.hidden) {
                    guard !placed.contains(row.topic), moved.insert(row.topic).inserted else {
                        above.append(Above(depth: row.depth, hidden: true, dropped: true))
                        continue
                    }
                    let own = project(row.topic)
                    shown.elsewhere = own != (anchor.map { project($0.topic) } ?? sections[index].title)
                    shown.managedBy = nil
                }
                out.append(shown)
                above.append(Above(depth: row.depth, hidden: false, dropped: false, shown: (shown.depth, row.topic)))
            }
            kept.sections[index].rows = out
        }
        return kept
    }

    /// The rows search keeps, in order: a row `matches` keeps the rows
    /// beneath it; one that does not stays while a row beneath it matches.
    public static func matching(_ rows: [KitListRow], _ matches: (String) -> Bool) -> [KitListRow] {
        var out: [KitListRow] = []
        func keep(_ block: ArraySlice<KitListRow>) {
            guard let head = block.first else { return }
            if matches(head.topic) {
                out.append(contentsOf: block)
                return
            }
            let at = out.count
            for member in blocks(block.dropFirst()) { keep(member) }
            if out.count > at { out.insert(head, at: at) }
        }
        for block in blocks(rows[...]) { keep(block) }
        return out
    }

    /// Each row with every row beneath it.
    static func blocks(_ rows: ArraySlice<KitListRow>) -> [ArraySlice<KitListRow>] {
        var found: [ArraySlice<KitListRow>] = []
        var start = rows.startIndex
        for index in rows.indices.dropFirst() where rows[index].depth <= rows[start].depth {
            found.append(rows[start..<index])
            start = index
        }
        if !rows.isEmpty { found.append(rows[start...]) }
        return found
    }

    /// What Mark as Read covers, each once, over the whole list: each of
    /// `chats` itself, then each of its rows with every row beneath it,
    /// wherever they are; each of `projects`, every row of its section.
    public func covers(chats: [String], projects: [String]) -> [String] {
        var covered: [String] = []
        var seen: Set<String> = []
        func add(_ id: String) { if seen.insert(id).inserted { covered.append(id) } }
        for chat in chats {
            add(chat)
            for section in sections {
                for block in Self.blocks(section.rows[...]).flatMap(Self.nestedBlocks) where block.first?.topic == chat {
                    block.forEach { add($0.topic) }
                }
            }
        }
        for project in projects {
            for section in sections where section.title == project { section.rows.forEach { add($0.topic) } }
        }
        return covered
    }

    /// Every block at any depth: each row with every row beneath it.
    private static func nestedBlocks(_ block: ArraySlice<KitListRow>) -> [ArraySlice<KitListRow>] {
        [block] + blocks(block.dropFirst()).flatMap(nestedBlocks)
    }

    /// What Mark all as read covers, each once: the Master, then every row in
    /// order, then any of `topics` in no row.
    public func all(_ topics: [String]) -> [String] {
        var seen: Set<String> = []
        return ((master.map { [$0] } ?? []) + sections.flatMap { $0.rows.map(\.topic) } + topics).filter { seen.insert($0).inserted }
    }

    /// With the sibling rows `topics` names, each with every row beneath it,
    /// in that order where they stood, wherever those siblings are listed:
    /// a manual reorder as this device shows it until the server's reply.
    public func reordered(_ topics: [String]) -> KitChatList {
        let wanted = Set(topics)
        func arrange(_ rows: ArraySlice<KitListRow>) -> [KitListRow] {
            let blocks = Self.blocks(rows)
            let moving = Dictionary(
                blocks.filter { wanted.contains($0.first!.topic) }.map { ($0.first!.topic, $0) }, uniquingKeysWith: { first, _ in first })
            var order = topics.filter { moving[$0] != nil }.makeIterator()
            return blocks.flatMap { block -> [KitListRow] in
                let head = block.first!
                let placed = wanted.contains(head.topic) ? order.next().flatMap { moving[$0] } ?? block : block
                return [placed.first!] + arrange(placed.dropFirst())
            }
        }
        var list = self
        for index in list.sections.indices { list.sections[index].rows = arrange(list.sections[index].rows[...]) }
        return list
    }
}

extension TreeSection {
    /// Rows nested from the list's, each beneath the nearest row above it one
    /// level up; a row whose chat `topic` cannot give goes, with its team.
    static func nested(_ rows: [KitListRow], topic: (String) -> Topic?) -> [TreeRow] {
        var index = 0
        func level(_ depth: UInt32) -> [TreeRow] {
            var found: [TreeRow] = []
            while index < rows.count, rows[index].depth >= depth {
                let row = rows[index]
                index += 1
                let team = level(row.depth + 1)
                guard let chat = topic(row.topic) else { continue }
                found.append(TreeRow(topic: chat, team: team, managedBy: row.managedBy, elsewhere: row.elsewhere, band: row.band))
            }
            return found
        }
        return level(0)
    }
}
