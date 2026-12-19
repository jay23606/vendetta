import QuartzCore
import SwiftUI
import UIKit
import os

/// One entry of a chat's list: a row of messages with what draws around it, or a
/// line above or below the rows. Its look is all it draws from: an entry whose look
/// is unchanged is never drawn again.
struct ChatItem: Equatable {
    let id: String
    /// What its height depends on, as a number (`ChatView.revision`): another number,
    /// another height to measure. What only lights it up, as a search match, keeps it.
    let revision: UInt64
    let look: Look

    enum Look: Equatable {
        case row(ChatView.RowLook)
        /// Any other entry, drawn by the chat from its state; what it shows, as text.
        case line(String)
    }

    init(id: String, revision: UInt64 = 0, look: Look) {
        self.id = id
        self.revision = revision
        self.look = look
    }

    /// What kind of entry it is: a line's text, or a row's kind and messages.
    /// Revisions of different kinds of entry never alias in the height cache.
    var lookHash: Int {
        var hasher = Hasher()
        switch look {
        case .row(let look):
            hasher.combine(look.row.isFolded)
            hasher.combine(look.row.messages.count)
        case .line(let line):
            hasher.combine(line)
        }
        return hasher.finalize()
    }

    static func == (a: ChatItem, b: ChatItem) -> Bool { a.id == b.id && a.revision == b.revision && a.look == b.look }
}

/// The heights chat entries measured, by what they drew and where: a chat opened
/// again, or rows scrolled back to, take them without laying out their content.
/// Only heights, in whole pixels; the oldest leave past `limit`.
@MainActor
final class RowHeightCache {
    static let shared = RowHeightCache(limit: 8_000)

    struct Key: Hashable {
        let id: String
        let revision: UInt64
        let lookHash: Int
        /// The list's width, in pixels.
        let widthPx: Int
        let scale: Int
        let dynamicTypeSize: DynamicTypeSize
        let hidesToolCalls: Bool
    }

    let limit: Int
    private var heights: [Key: CGFloat] = [:]
    /// Keys in the order they arrived; `heights` holds those from `head` on.
    private var order: [Key] = []
    private var head = 0

    nonisolated init(limit: Int = 8_000) { self.limit = max(1, limit) }

    var count: Int { heights.count }

    func height(_ key: Key) -> CGFloat? { heights[key] }

    func set(_ height: CGFloat, for key: Key) {
        guard heights.updateValue(height, forKey: key) == nil else { return }
        order.append(key)
        while heights.count > limit {
            heights[order[head]] = nil
            head += 1
        }
        if head > limit {
            order.removeFirst(head)
            head = 0
        }
    }
}

/// A chat's list as UIKit draws it: a collection view with one cell per entry,
/// each a SwiftUI view, laid out by `ChatLayout`.
///
/// UIKit lays out the cells around the offset it scrolls to, so what shows is
/// never blank and the list is never built anew. The reader follows the newest
/// message from opening the chat until they scroll away from it or open a row
/// that grows past it, and again once they scroll back or jump to it: then the
/// end stays at the bottom whatever changes size (rows, the keyboard, the bars
/// below). Scrolled up, the row at the top of what shows stays where it is on
/// screen as entries arrive, change, or leave above and below it, and as rows
/// above settle from their estimated heights.
@MainActor @Observable
final class ChatScroll: NSObject {
    /// How far the content is pulled up past where it rests.
    private(set) var pull: CGFloat = 0
    /// Within a short scroll of the newest message.
    private(set) var nearEnd = true
    /// Within half a screen of the oldest entry, as the reader scrolled there,
    /// or in a chat that fits on the screen.
    private(set) var nearTop = false

    /// The reader follows the newest message.
    @ObservationIgnored private(set) var following = true
    /// A scroll that ends within this of the end follows.
    static let pinned: CGFloat = 16
    /// The chat has rows to show; an empty one shows its placeholder instead.
    @ObservationIgnored var holdsRows = false
    /// Called when a drag that began at the end holds a pull past `distance`.
    @ObservationIgnored var crossed: (() -> Void)?
    @ObservationIgnored var distance: CGFloat = 100
    /// Called once the reader comes to rest at the end, following: the chat keeps fewer rows.
    @ObservationIgnored var restedAtEnd: (() -> Void)?
    /// Asked to render ahead the messages of entries about to show.
    @ObservationIgnored var prefetch: (([String]) -> Void)?

    init(cache: RowHeightCache? = nil) {
        self.cache = cache ?? .shared
        super.init()
    }

    /// The list, its layout, and what it draws.
    @ObservationIgnored private(set) var view: ChatCollectionView?
    @ObservationIgnored let layout = ChatLayout()
    @ObservationIgnored private var source: UICollectionViewDiffableDataSource<Int, String>?
    @ObservationIgnored private(set) var items: [ChatItem] = []
    @ObservationIgnored private var entries: [String: ChatItem] = [:]
    @ObservationIgnored private var render: (ChatItem) -> AnyView = { _ in AnyView(EmptyView()) }
    @ObservationIgnored private var native: (ChatItem) -> ChatBubble.Row? = { _ in nil }
    @ObservationIgnored private var actions: ChatBubble.Actions?
    /// The entries whose cells UIKit drew when last configured: one moving between UIKit
    /// and SwiftUI is drawn anew in a cell of the other kind, never reconfigured in place.
    @ObservationIgnored private var bubbles = Set<String>()
    @ObservationIgnored private var environment = EnvironmentValues()
    /// What the environment last drew with that cells take from it.
    @ObservationIgnored private var drawnWith: (ColorScheme, DynamicTypeSize, Bool)?

    /// Entries drawn since they were last measured: each stays until it is measured.
    @ObservationIgnored private var dirty = Set<String>()
    #if targetEnvironment(simulator) && arch(x86_64)
        /// SwiftUI cells configured from cached heights whose unconstrained height hasn't been checked yet on isim.
        @ObservationIgnored private var unverified = Set<String>()
    #endif
    /// The cell each entry was last drawn in, on screen or prepared ahead of it.
    @ObservationIgnored private var cells: [String: Weak] = [:]
    /// A pass to measure what `dirty` holds is due on the main queue.
    @ObservationIgnored private var flushing = false

    struct Weak {
        weak var cell: ChatCell?
    }
    /// What each entry's height in the layout was measured for, here or in `cache`.
    @ObservationIgnored private var measuredKeys: [String: RowHeightCache.Key] = [:]
    /// What key each live `cells[id]` currently hosts in `host.rootView`.
    @ObservationIgnored private var cellKeys: [String: RowHeightCache.Key] = [:]
    @ObservationIgnored private var measuring = false
    let cache: RowHeightCache
    /// The list moves its own offset, for rows above what shows settling: not the reader scrolling.
    @ObservationIgnored var adjustingOffset = false
    /// `set(_:)` is applying a programmatic offset of `ChatScroll`'s own.
    @ObservationIgnored private var settingOffset = false
    /// Layout / diffing pass underway: UIKit bounds clamps do not stop following.
    @ObservationIgnored private var inLayout = false

    /// A cell laid its entry out at this size, as it first drew it, as its content changed
    /// size by itself (a card opening, a table or a card settling, something loading), or
    /// as a cell taken for another entry. At the list's width, that is the entry's height:
    /// one the layout holds already is left alone; any other is taken, as `cache` holds it.
    private func resized(_ id: String, to size: CGSize) {
        guard let view, layout.index[id] != nil, let key = key(id) else { return }
        let scale = scale
        // A cell not placed yet lays out at another width: measured as the list lays out.
        guard abs(size.width - view.bounds.width) < 0.5 / scale else { return }
        let height = (size.height * scale).rounded() / scale
        let sameKey = current(id, key)
        #if DEBUG && targetEnvironment(simulator) && arch(x86_64)
            // Ignore container-only resizes emitted on isim when layout shrinks cell frame below drawn content.
            if sameKey, let cell = cells[id]?.cell, abs(height - cell.bounds.height) < 0.5 / scale,
                let old = layout.measuredHeight(of: id), let drawn = drawnHeights[id],
                abs(old - height) < 0.5 / scale, abs(drawn - height) > 1
            {
                return
            }
        #endif
        #if DEBUG
            drawnHeights[id] = height
        #endif
        if sameKey, let old = layout.measuredHeight(of: id), abs(height - old) < 0.5 / scale { return }
        measuredKeys[id] = key
        // Internal @State toggles while place is held must not overwrite the unexpanded cache key.
        if !(sameKey && Date.now < heldUntil) { cache.set(height, for: key) }
        dirty.remove(id)
        if layout.set(height, for: id, above: aboveTop(id)) {
            heightsChanged = true
            relayout()
        }
    }

    /// Heights changed since the list last laid out for them.
    @ObservationIgnored private var heightsChanged = false

    /// Lays the list out again for heights that changed or entries to measure: soon, or,
    /// from inside a layout pass, where UIKit drops a request for another, on the main
    /// queue next. Entries to measure stay in `dirty` until a pass measures them.
    private func relayout() {
        guard let view else { return }
        view.setNeedsLayout()
        guard !flushing else { return }
        flushing = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.flushing = false
            guard let view = self.view, self.heightsChanged || !self.dirty.isEmpty else { return }
            UIView.performWithoutAnimation {
                if self.heightsChanged {
                    self.heightsChanged = false
                    self.layout.invalidateLayout()
                }
                view.setNeedsLayout()
                view.layoutIfNeeded()
            }
        }
    }

    /// Pixels per point on the list's screen.
    private var scale: CGFloat {
        let scale = view?.traitCollection.displayScale ?? 0
        return scale > 0 ? scale : 3
    }

    /// What an entry's height is measured for: what it draws, at the list's width and text size.
    private func key(_ id: String) -> RowHeightCache.Key? {
        guard let item = entries[id], let view, view.bounds.width > 0 else { return nil }
        let scale = scale
        return RowHeightCache.Key(
            id: id, revision: item.revision, lookHash: item.lookHash, widthPx: Int((view.bounds.width * scale).rounded()),
            scale: Int(scale.rounded()), dynamicTypeSize: environment.dynamicTypeSize, hidesToolCalls: environment.hidesToolCalls)
    }

    /// Whether the layout holds an entry's height as it draws now.
    private func current(_ id: String, _ key: RowHeightCache.Key?) -> Bool {
        guard let key else { return false }
        return layout.measured(id) && measuredKeys[id] == key
    }

    /// The layout takes the heights `cache` holds for entries as they draw now; one
    /// measured for something else is measured again, from the height it had.
    func seed() {
        guard view != nil else { return }
        for id in layout.ids {
            let key = key(id)
            if current(id, key) { continue }
            if let key, let height = cache.height(key) {
                layout.seed(height, for: id)
            measuredKeys[id] = key
                #if DEBUG
                    PerfProbe.counts.hits += 1
                #endif
            } else if layout.measured(id) || measuredKeys[id] != nil {
                layout.unmeasure(id)
                measuredKeys[id] = nil
                // A row whose cell showed it is measured again: SwiftUI's in its cell, UIKit's by its layout.
                if cells[id]?.cell?.id == id || bubbles.contains(id) { dirty.insert(id) }
            }
        }
        premeasurePending = true
    }

    /// A row the reader opens or closes grows in place, below what shows, until then.
    @ObservationIgnored private var heldUntil = Date.distantPast
    /// An animated scroll to the end under way.
    @ObservationIgnored private var animatingToEnd = false
    /// An entry to scroll to once it is in the list.
    @ObservationIgnored private var pending: (id: String, center: Bool, animated: Bool)?
    /// An entry scrolled to, held there as rows around it settle to their heights, until then.
    @ObservationIgnored private var centering: (id: String, center: Bool, until: Date)?
    /// An animated scroll the app started is under way.
    @ObservationIgnored private var scrollAnimating = false
    /// How far the content's end sits above the bottom at rest, as in a chat
    /// too short to fill the screen; only a pull past it counts.
    @ObservationIgnored private var resting: CGFloat = 0
    /// The current drag began at the end, not scrolling down to it.
    @ObservationIgnored private var fromEnd: Bool?
    @ObservationIgnored private var holding: Task<Void, Never>?
    /// A flick runs past the end only for a moment; a pull held there this long refreshes.
    static let hold: UInt64 = 350_000_000

    static let log = Logger(subsystem: "dev.gngeorgiev.vendetta", category: "chat")

    // MARK: The list

    func make() -> ChatCollectionView {
        if let view { return view }
        layout.scroll = self
        let view = ChatCollectionView(frame: .zero, collectionViewLayout: layout)
        view.scroll = self
        view.backgroundColor = .clear
        view.contentInsetAdjustmentBehavior = .never
        view.alwaysBounceVertical = true
        view.keyboardDismissMode = .interactive
        view.allowsSelection = false
        view.delegate = self
        view.prefetchDataSource = self
        view.isPrefetchingEnabled = true
        let cells = UICollectionView.CellRegistration<ChatCell, String> { [weak self] cell, _, id in
            self?.configure(cell, id)
        }
        let bubbles = UICollectionView.CellRegistration<ChatBubbleCell, String> { [weak self] cell, _, id in
            self?.configure(cell, id)
        }
        // A common row is drawn by UIKit (`ChatBubble`), every other by SwiftUI.
        source = UICollectionViewDiffableDataSource(collectionView: view) { [weak self] view, path, id in
            if self?.bubble(id) != nil { return view.dequeueConfiguredReusableCell(using: bubbles, for: path, item: id) }
            return view.dequeueConfiguredReusableCell(using: cells, for: path, item: id)
        }
        self.view = view
        apply(items, reconfiguring: [])
        #if DEBUG
            if PerfProbe.on { probe.watch(self) }
        #endif
        return view
    }

    private func configure(_ cell: ChatCell, _ id: String) {
        guard let item = entries[id] else { return }
        bubbles.remove(id)
        let currentKey = key(id)
        cell.id = id
        cells[id] = Weak(cell: cell)
        if let currentKey { cellKeys[id] = currentKey } else { cellKeys.removeValue(forKey: id) }
        // Measured as it draws now already, as a row scrolled back to or measured ahead: not
        // again. Otherwise measured before it shows, prepared ahead of the scroll or not.
        if !current(id, currentKey) {
            dirty.insert(id)
            #if DEBUG
                // The height it drew before is another revision's: never read as this one's.
                drawnHeights.removeValue(forKey: id)
            #endif
            relayout()
        }
        cell.resized = { [weak self] size in self?.resized(id, to: size) }
        if let row = takeBuilt(id, currentKey) {
            #if targetEnvironment(simulator) && arch(x86_64)
                unverified.remove(id)
            #endif
            cell.show(built: row)
        } else {
            #if targetEnvironment(simulator) && arch(x86_64)
                if current(id, currentKey) { unverified.insert(id) } else { unverified.remove(id) }
            #endif
            cell.show(content(item))
        }
    }

    /// An entry UIKit draws (`ChatBubble`), as it draws now; nil for one SwiftUI draws.
    private func bubble(_ id: String) -> ChatBubble.Row? {
        entries[id].flatMap(native)
    }

    private func configure(_ cell: ChatBubbleCell, _ id: String) {
        guard let row = bubble(id) else { return }
        busyPass = true
        bubbles.insert(id)
        cell.id = id
        if !current(id, key(id)) {
            dirty.insert(id)
            relayout()
        }
        cell.show(row, actions: actions)
    }

    /// The chat's entries as it now draws them, the safe area around them, and its environment;
    /// the common rows UIKit draws (`native`) and what their taps and menus do.
    func update(
        items new: [ChatItem], insets: EdgeInsets, environment: EnvironmentValues, render: @escaping (ChatItem) -> AnyView,
        native: @escaping (ChatItem) -> ChatBubble.Row? = { _ in nil }, actions: ChatBubble.Actions? = nil
    ) {
        #if DEBUG
            PerfProbe.counts.updates += 1
        #endif
        self.render = render
        self.native = native
        self.actions = actions
        self.environment = environment
        let traits = (environment.colorScheme, environment.dynamicTypeSize, environment.hidesToolCalls)
        let redraw = drawnWith.map { $0 != traits } ?? false
        drawnWith = traits
        if let view {
            let was = inLayout
            inLayout = true
            defer { inLayout = was }
            let inset = UIEdgeInsets(top: insets.top, left: 0, bottom: insets.bottom, right: 0)
            if view.contentInset != inset {
                view.contentInset = inset
                view.verticalScrollIndicatorInsets = inset
            }
        }
        // Drawn ahead in another environment: drawn again as they show.
        if redraw { built.removeAll() }
        guard redraw || new != items else { return }
        var changed: [String] = []
        if redraw {
            changed = new.map(\.id).filter { entries[$0] != nil }
        } else {
            for item in new where entries[item.id].map({ $0.look != item.look }) ?? false { changed.append(item.id) }
        }
        apply(new, reconfiguring: changed)
    }

    private func apply(_ new: [ChatItem], reconfiguring changed: [String]) {
        applying = true
        defer {
            applying = false
            busyPass = true
        }
        let wasInLayout = inLayout
        inLayout = true
        defer { inLayout = wasInLayout }
        // One entry per ID, as the list needs.
        var seen = Set<String>()
        let unique = new.filter { seen.insert($0.id).inserted }
        guard let view, let source else {
            items = unique
            entries = Dictionary(unique.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            return
        }
        view.layoutIfNeeded()
        let anchor = pinsEnd ? nil : topRow()
        items = unique
        entries = Dictionary(unique.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        layout.ids = unique.map(\.id)
        cells = cells.filter { entries[$0.key] != nil && $0.value.cell?.id == $0.key }
        cellKeys = cellKeys.filter { cells[$0.key] != nil }
        dirty = dirty.filter { entries[$0] != nil }
        #if targetEnvironment(simulator) && arch(x86_64)
            unverified = unverified.filter { entries[$0] != nil }
        #endif
        built = built.filter { entries[$0.key] != nil }
        #if DEBUG
            drawnHeights = drawnHeights.filter { entries[$0.key] != nil }
        #endif
        // Entries measured before as they draw now take their heights: placed at them from the start.
        seed()
        var snapshot = NSDiffableDataSourceSnapshot<Int, String>()
        snapshot.appendSections([0])
        snapshot.appendItems(layout.ids)
        let kept = changed.filter { seen.contains($0) }
        #if DEBUG
            PerfProbe.counts.applies += 1
            PerfProbe.counts.reconfigured += kept.count
            // Drawn again: what they drew before says nothing of how tall they draw now.
            for id in kept { drawnHeights.removeValue(forKey: id) }
        #endif
        bubbles = bubbles.filter { entries[$0] != nil }
        let switched = kept.filter { id in entries[id].map { native($0) != nil } != bubbles.contains(id) }
        if !switched.isEmpty { snapshot.reloadItems(switched) }
        let reconfigured = kept.filter { !switched.contains($0) }
        if !reconfigured.isEmpty { snapshot.reconfigureItems(reconfigured) }
        UIView.performWithoutAnimation {
            if let anchor {
                // Where the reader's row will be, before the list takes the change: it updates
                // its cells there, never making (and measuring) cells for rows that arrived above
                // at the offset the reader left.
                layout.prepare()
                if view.contentSize != layout.collectionViewContentSize { view.contentSize = layout.collectionViewContentSize }
                restore(anchor)
            }
            source.apply(snapshot, animatingDifferences: false)
            // Placed for the entries as they now are before any cell is: cells are made, and
            // measured, only for what shows where the reader stays (not for the rows that
            // arrived above at the old offset), and no frame shows the offset without them.
            layout.invalidateLayout()
            layout.prepare()
            if view.contentSize != layout.collectionViewContentSize { view.contentSize = layout.collectionViewContentSize }
            if let anchor { restore(anchor) } else if pinsEnd { pin() }
            view.layoutIfNeeded()
        }
        if let pending, layout.index[pending.id] != nil {
            self.pending = nil
            scroll(to: pending.id, center: pending.center, animated: pending.animated)
        }
        metrics()
        premeasureSoon()
    }

    /// Measures the entries drawn since they were last measured, on screen or in cells
    /// UIKit prepared ahead of the scroll: their heights settle, the offset moving with
    /// those above what shows. Whether the layout changed: the list then places its cells
    /// again in the same pass (`ChatCollectionView.layoutSubviews`), never showing a frame
    /// of cells at heights the layout no longer holds.
    private func measureDrawn() -> Bool {
        guard let view else { return false }
        var changed = heightsChanged
        heightsChanged = false
        #if targetEnvironment(simulator) && arch(x86_64)
            if !unverified.isEmpty, view.bounds.width > 0 {
                let ids = unverified
                unverified.removeAll()
                var shift: CGFloat = 0
                for id in ids {
                    guard !dirty.contains(id), let cell = cells[id]?.cell, cell.id == id, let key = key(id),
                        layout.index[id] != nil
                    else { continue }
                    let fit = cell.fittingHeight(width: view.bounds.width)
                    #if DEBUG
                        drawnHeights[id] = fit
                    #endif
                    let above = aboveTop(id)
                    let was = layout.height(of: id)
                    if layout.set(fit, for: id, above: false) {
                        cache.set(fit, for: key)
                        changed = true
                        if above { shift += fit - was }
                    }
                }
                layout.shift(by: shift)
            }
        #endif
        if !dirty.isEmpty, !measuring, view.bounds.width > 0 {
            measuring = true
            defer { measuring = false }
            let ids = Array(dirty)
            dirty.removeAll()
            if measure(ids, now: false) { changed = true }
            heightsChanged = false
        }
        if changed { layout.invalidateLayout() }
        return changed
    }

    /// Runs a layout pass of the list's: UIKit moving the offset meanwhile is not the reader scrolling.
    func layingOut(_ pass: () -> Void) {
        let wasInLayout = inLayout
        inLayout = true
        defer { inLayout = wasInLayout }
        pass()
    }

    /// Measures these entries as they draw now, in the cells drawing them (on screen or
    /// prepared ahead), else off screen; with no IDs, the cells on screen. Those whose
    /// heights the layout holds as they draw now only when `fresh`, as a row the reader
    /// opened that grows by itself. Whether any height changed.
    @discardableResult func measure(_ ids: [String]? = nil, now: Bool = true, fresh: Bool = false) -> Bool {
        // Not laid out yet: nothing to measure at; they stay to measure.
        guard let view, view.bounds.width > 0 else {
            if let ids { dirty.formUnion(ids) }
            return false
        }
        var targets: [(String, ChatCell?)] = []
        if let ids {
            targets = ids.map { id in
                let key = self.key(id)
                let cell = cells[id]?.cell.flatMap { $0.id == id && (key == nil || cellKeys[id] == key) ? $0 : nil }
                return (id, cell)
            }
        } else {
            for case let cell as ChatCell in view.visibleCells {
                // Only a cell showing its entry where the list has it: one on its way out keeps the ID it had.
                guard let id = cell.id, let path = view.indexPath(for: cell), layout.ids.indices.contains(path.item),
                    layout.ids[path.item] == id
                else { continue }
                targets.append((id, cell))
            }
        }
        var changed = false
        /// How far entries above what shows moved it, applied once: each entry is placed
        /// from where the layout last put it, not from an offset already moved for another.
        var shift: CGFloat = 0
        for (id, cell) in targets {
            guard let item = entries[id], let key = key(id) else { continue }
            let sameKey = current(id, key)
            if !fresh, sameKey { continue }
            let height: CGFloat
            if let row = native(item) {
                height = ChatBubble.height(row, width: view.bounds.width)
            } else if let cell {
                height = cell.fittingHeight(width: view.bounds.width)
                #if DEBUG
                    drawnHeights[id] = height
                    PerfProbe.counts.measured += 1
                #endif
            } else {
                height = offscreenHeight(item, key)
            }
            measuredKeys[id] = key
            // The height it last measured, a card it opened included: one that draws
            // otherwise later says so (`resized`).
            if !(sameKey && Date.now < heldUntil) { cache.set(height, for: key) }
            let above = aboveTop(id)
            let was = layout.height(of: id)
            if layout.set(height, for: id, above: false) {
                changed = true
                if above { shift += height - was }
            }
        }
        layout.shift(by: shift)
        if changed && now {
            layout.invalidateLayout()
            view.layoutIfNeeded()
        }
        if changed { revealed() }
        return changed
    }

    /// An entry's content as its cell shows it.
    private func content(_ item: ChatItem) -> AnyView {
        // A row under the status bar is as tall as anywhere: the list keeps clear of the bars itself.
        AnyView(render(item).environment(\.self, environment).id(item.id).ignoresSafeArea())
    }

    /// An entry's height as `cache` holds it, else drawn off screen as its cell draws it:
    /// kept, for its cell to show as it is once it scrolls in (`built`).
    private func offscreenHeight(_ item: ChatItem, _ key: RowHeightCache.Key) -> CGFloat {
        if let height = cache.height(key) { return height }
        guard let view else { return layout.height(of: item.id) }
        if let row = native(item) {
            // Laid out by UIKit as its cell lays it out: nothing to draw ahead.
            let height = ChatBubble.height(row, width: view.bounds.width)
            cache.set(height, for: key)
            return height
        }
        let built = ChatCell.build(content(item))
        let size = built.host.sizeThatFits(in: CGSize(width: view.bounds.width, height: .greatestFiniteMagnitude))
        keep(built, for: item.id, key)

        let scale = scale
        let height = (size.height * scale).rounded() / scale
        cache.set(height, for: key)
        #if DEBUG
            PerfProbe.counts.premeasured += 1
        #endif
        return height
    }

    // MARK: Measuring ahead

    /// Entries the list may need soon may not be measured yet: `premeasure` looks.
    @ObservationIgnored private var premeasurePending = false
    /// Entries UIKit says are about to show, measured first.
    @ObservationIgnored private var ahead: [String] = []
    @ObservationIgnored private var ticker: CADisplayLink?
    /// Entries drawn off screen to measure them, kept as drawn, by entry, the newest last:
    /// a cell shows one as it is, never drawing that entry again as it scrolls in.
    @ObservationIgnored private var built: [String: (key: RowHeightCache.Key, row: ChatCell.Built)] = [:]
    /// How many entries drawn ahead are kept: the first drawn, nearest what shows.
    static let builtLimit = 30

    private func keep(_ row: ChatCell.Built, for id: String, _ key: RowHeightCache.Key) {
        guard built[id] != nil || built.count < Self.builtLimit else { return }
        built[id] = (key, row)
    }

    /// The entry drawn ahead as it draws now, taken out for its cell.
    private func takeBuilt(_ id: String, _ key: RowHeightCache.Key?) -> ChatCell.Built? {
        guard let kept = built.removeValue(forKey: id) else { return nil }
        return kept.key == key ? kept.row : nil
    }
    /// This layout pass showed a new row UIKit draws or took a change (`applying` while it
    /// does): it lays nothing out ahead.
    @ObservationIgnored private var busyPass = false
    @ObservationIgnored private var applying = false
    /// How many entries past each end of what shows `layAhead` prepares.
    static let layAheadRows = 8
    /// The longest a frame's turn at laying out ahead takes past its first entry.
    static let layAheadBudget: CFTimeInterval = 0.002

    /// Lays out ahead the rows UIKit draws next to what shows, a few a frame, in frames
    /// that showed no new one and took no change: as the reader scrolls, a row coming in
    /// only places what was laid out (`ChatBubble.layout`), even one whose height `cache` held.
    func layAhead() {
        guard !applying else { return }
        defer { busyPass = false }
        guard !busyPass, let view, view.bounds.width > 0, !layout.ids.isEmpty else { return }
        let ids = layout.ids
        let top = view.contentOffset.y + view.adjustedContentInset.top
        let bottom = view.contentOffset.y + view.bounds.height - view.adjustedContentInset.bottom
        let first = min(layout.first(below: top) ?? ids.count, ids.count)
        let last = min(layout.first(below: bottom) ?? ids.count, ids.count - 1)
        let start = CACurrentMediaTime()
        var order: [Int] = []
        for step in 1...Self.layAheadRows {
            if first - step >= 0 { order.append(first - step) }
            if last + step < ids.count { order.append(last + step) }
        }
        for index in order {
            guard let item = entries[ids[index]], let row = native(item) else { continue }
            if ChatBubble.prepare(row, width: view.bounds.width), CACurrentMediaTime() - start > Self.layAheadBudget { return }
        }
    }

    /// The longest a frame's turn at measuring ahead takes past its first entry.
    static let premeasureBudget: CFTimeInterval = 0.002
    /// How far above and below what shows entries are measured ahead, in screens; above,
    /// at least a page of rows (`ChatView.page`), as a chat opens or loads them, however
    /// short they are.
    static let premeasureAbove: CGFloat = 3
    static let premeasureBelow: CGFloat = 1
    static let premeasureRows = 60
    /// When the list last moved; it measures ahead only once it has rested this long.
    @ObservationIgnored private var lastMoved: CFTimeInterval = 0
    static let premeasureRest: CFTimeInterval = 0.25
    /// A list coming on screen counts as moving this much longer: the screen's own
    /// transition (a chat pushed, a sheet closing) plays without rows drawn off screen.
    static let appearRest: CFTimeInterval = 0.5

    /// The list came on screen.
    func appeared() {
        lastMoved = CACurrentMediaTime() + Self.appearRest
    }

    /// Measures entries not measured yet in turns, a turn a frame, from the next frame on,
    /// while the list rests: never while it opens or applies a change, nor as it scrolls,
    /// when UIKit prepares the cells about to show and they are measured as it lays out
    /// (measured here too, they would be laid out twice).
    private func premeasureSoon() {
        guard premeasurePending, let view, view.window != nil else { return }
        if let ticker {
            ticker.isPaused = false
            return
        }
        let ticker = CADisplayLink(target: Ticker(self), selector: #selector(Ticker.tick(_:)))
        ticker.add(to: .main, forMode: .common)
        self.ticker = ticker
    }

    private final class Ticker: NSObject {
        weak var scroll: ChatScroll?
        init(_ scroll: ChatScroll) { self.scroll = scroll }
        @objc func tick(_ link: CADisplayLink) {
            MainActor.assumeIsolated {
                guard let scroll else { return link.invalidate() }
                if !scroll.premeasure() { link.isPaused = true }
            }
        }
    }

    /// The next entry to measure ahead: those UIKit said were about to show, then the
    /// nearest above what shows (what scrolling up and older pages reach), then those
    /// below, then those showing whose cells were not measured as they draw now (a new
    /// revision drawing the same, a new width); only within a few screens.
    private func nextToMeasure() -> String? {
        while let id = ahead.popLast() {
            if layout.index[id] != nil, !layout.measured(id) { return id }
        }
        guard let view else { return nil }
        let ids = layout.ids
        let top = view.contentOffset.y + view.adjustedContentInset.top
        let bottom = view.contentOffset.y + view.bounds.height - view.adjustedContentInset.bottom
        let screen = max(bottom - top, 1)
        let first = layout.first(below: top) ?? ids.count
        let last = layout.first(below: bottom) ?? ids.count
        let lowest = min(layout.first(below: top - Self.premeasureAbove * screen) ?? 0, max(first - Self.premeasureRows, 0))
        let highest = min(layout.first(below: bottom + Self.premeasureBelow * screen) ?? ids.count, ids.count - 1)
        if first > lowest {
            for i in stride(from: min(first, ids.count) - 1, through: lowest, by: -1) where !layout.measured(ids[i]) { return ids[i] }
        }
        if last + 1 <= highest {
            for i in (last + 1)...highest where !layout.measured(ids[i]) { return ids[i] }
        }
        for i in min(first, ids.count)..<min(last + 1, ids.count) where !layout.measured(ids[i]) { return ids[i] }
        return nil
    }

    /// One turn at measuring ahead: entries not laid out drawn off screen, the first and
    /// then those `cache` holds within the turn's time; rows above what shows move the
    /// offset with them. Whether any are left; while the list moves, it waits.
    @discardableResult func premeasure() -> Bool {
        guard premeasurePending, let view, view.window != nil, view.bounds.width > 0 else { return false }
        let start = CACurrentMediaTime()
        if view.isTracking || view.isDragging || view.isDecelerating || scrollAnimating || animatingToEnd
            || start - lastMoved < Self.premeasureRest
        {
            return true
        }
        var drawn = false
        var changed = false
        /// How far rows above what shows moved it, applied at once: on the pixel grid,
        /// where UIKit keeps offsets, a move per row would round each time.
        var shift: CGFloat = 0
        while true {
            guard let id = nextToMeasure() else {
                premeasurePending = false
                break
            }
            guard let item = entries[id], let key = key(id) else { break }
            let cached = cache.height(key) != nil
            // One entry drawn a turn: a long one alone takes a frame's time.
            if !cached && drawn { break }
            drawn = drawn || !cached
            let height = offscreenHeight(item, key)
            measuredKeys[id] = key
            let above = aboveTop(id)
            let was = layout.height(of: id)
            if layout.set(height, for: id, above: false) {
                changed = true
                if above { shift += height - was }
            }
            if CACurrentMediaTime() - start >= Self.premeasureBudget { break }
        }
        if changed {
            layout.shift(by: shift)
            let wasInLayout = inLayout
            inLayout = true
            defer { inLayout = wasInLayout }
            UIView.performWithoutAnimation {
                layout.invalidateLayout()
                view.layoutIfNeeded()
            }
            metrics()
        }
        return premeasurePending
    }

    /// Whether an entry starts above the top of what shows: a change of its height moves what shows.
    private func aboveTop(_ id: String) -> Bool {
        guard let view, let frame = layout.frame(of: id) else { return false }
        return frame.minY < view.contentOffset.y + view.adjustedContentInset.top
    }

    /// The entry at the top of what shows, and how far below the offset it starts.
    private func topRow() -> (id: String, offset: CGFloat)? {
        guard let view, let index = layout.first(below: view.contentOffset.y + view.adjustedContentInset.top) else { return nil }
        let id = layout.ids[index]
        guard let frame = layout.frame(of: id) else { return nil }
        return (id, frame.minY - view.contentOffset.y)
    }

    private func restore(_ anchor: (id: String, offset: CGFloat)) {
        guard let view, let frame = layout.frame(of: anchor.id) else { return }
        set(frame.minY - anchor.offset, clamped: !view.isDragging && !view.isDecelerating)
    }

    private func set(_ offset: CGFloat, clamped: Bool = true) {
        guard let view else { return }
        // On the pixel grid, where UIKit keeps offsets: a move of one pixel (a third of a point
        // at 3x) lands, and an offset already there is left alone.
        let scale = max(view.traitCollection.displayScale, 3)
        let target = ((clamped ? min(max(offset, top), end) : offset) * scale).rounded() / scale
        settingOffset = true
        defer { settingOffset = false }
        if abs(view.contentOffset.y - target) >= 0.5 / scale { view.contentOffset.y = target }
    }

    private var top: CGFloat { -(view?.adjustedContentInset.top ?? 0) }

    /// The offset of the very end, as the layout last placed the entries.
    var end: CGFloat {
        guard let view else { return 0 }
        return max(layout.collectionViewContentSize.height + view.adjustedContentInset.bottom - view.bounds.height, top)
    }

    /// Whether a change of size keeps the end at the bottom now.
    var pinsEnd: Bool {
        guard following, !held, let view else { return false }
        return Date.now >= heldUntil && !view.isDragging && !view.isDecelerating && !animatingToEnd
    }

    private func pin() { set(end) }

    /// The list placed its cells, as its size, insets, offset, or content changed. Whether
    /// it places them again in this pass: for heights its cells measured (not on the `last`
    /// pass, which leaves them to the next), or for an offset this moved to keep the end or
    /// an entry in place.
    func laidOut(last: Bool) -> Bool {
        let wasInLayout = inLayout
        inLayout = true
        defer { inLayout = wasInLayout }
        if !last, measureDrawn() { return true }
        if last, heightsChanged || !dirty.isEmpty { relayout() }
        premeasureSoon()
        guard let view else { return false }
        let offset = view.contentOffset.y
        if pinsEnd {
            pin()
        } else if let centering, Date.now < centering.until, !scrollAnimating, !view.isDragging, !view.isDecelerating,
            let target = target(of: centering.id, center: centering.center)
        {
            set(target)
        }
        metrics()
        return view.contentOffset.y != offset
    }

    // MARK: Moving

    /// Back to the newest message, following it from now on.
    func follow() {
        following = true
        centering = nil
        guard view != nil else { return }
        pin()
        metrics()
    }

    /// The jump button: back to the newest message from wherever the reader is.
    /// From far up it goes there at once; from near, it scrolls there.
    func jumpToEnd() {
        following = true
        centering = nil
        guard let view else { return }
        if end - view.contentOffset.y > 2 * view.bounds.height {
            pin()
            restedAtEnd?()
        } else {
            animatingToEnd = true
            view.animate(to: end)
        }
        metrics()
    }

    /// A card the reader opened makes row `id` reach below the screen's bottom: the list scrolls up by what
    /// shows short, keeping the row's top in view. The row's new height is known once it measures, so this
    /// waits for that, up to 10 seconds: the reveal ends once it has scrolled, when the reader takes hold of
    /// the list, and when the time is up, so a row growing later never moves a list read elsewhere.
    func reveal(row id: String) {
        revealing = (id, .now.addingTimeInterval(Self.revealWait))
        revealed()
        for delay in [0.2, 1, 3, 6] {
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in self?.revealed() }
        }
    }

    @ObservationIgnored private(set) var revealing: (id: String, until: Date)?
    static let revealWait: TimeInterval = 10

    /// Scrolls to what `reveal` waits for, when the row's height now reaches below the screen.
    private func revealed() {
        guard let (id, until) = revealing, Date.now < until, let view, let frame = layout.frame(of: id),
            !view.isTracking, !view.isDragging, !view.isDecelerating
        else { return }
        let inset = view.adjustedContentInset
        let short = frame.maxY + 8 - (view.contentOffset.y + view.bounds.height - inset.bottom)
        guard short > 1 else { return }
        let most = max(frame.minY - view.contentOffset.y - 24, 0)
        revealing = nil
        scrollAnimating = true
        view.animate(to: view.contentOffset.y + min(short, most))
        metrics()
    }

    /// Scrolled to something above the end on purpose, as a search match.
    func release() { following = false }

    /// Scrolls to an entry: its middle at the screen's, or its top at the top.
    /// One not in the list yet is scrolled to once it is.
    func scroll(to id: String, center: Bool, animated: Bool) {
        following = false
        guard let view, layout.index[id] != nil else {
            pending = (id, center, animated)
            return
        }
        view.layoutIfNeeded()
        centering = (id, center, .now.addingTimeInterval(1))
        guard let target = target(of: id, center: center) else { return }
        if animated {
            scrollAnimating = true
            view.animate(to: target)
        } else {
            // Rows around it settle to their heights as they show: placed again until it holds.
            for _ in 0..<4 {
                guard let target = self.target(of: id, center: center) else { break }
                set(target)
                view.layoutIfNeeded()
                measure()
            }
        }
        metrics()
    }

    private func target(of id: String, center: Bool) -> CGFloat? {
        guard let view, let frame = layout.frame(of: id) else { return nil }
        let room = view.bounds.height - view.adjustedContentInset.top - view.adjustedContentInset.bottom
        let offset = center
            ? frame.midY - room / 2 - view.adjustedContentInset.top
            : frame.minY - view.adjustedContentInset.top
        return min(max(offset, top), end)
    }

    /// The row the reader opens or closes grows or shrinks below what shows;
    /// they follow the newest message after it only if it still shows.
    func holdPlace() {
        heldUntil = .now.addingTimeInterval(1)
        holds += 1
        let hold = holds
        // Measured again as the row redraws, and once its animation ends: then whether it
        // still follows is decided, before any pass can take it to an end it left.
        for delay in [0.05, 0.4, 1.05] {
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                guard let self else { return }
                self.measure(fresh: true)
                let last = delay == 1.05 && hold == self.holds
                guard last || Date.now >= self.heldUntil, let view = self.view else { return }
                if !view.isDragging, !view.isDecelerating { self.following = view.contentOffset.y >= self.end - Self.pinned }
                if last { self.held = false }
            }
        }
        held = true
    }

    /// Holds placed by the reader opening rows, and whether the last has yet to decide if the chat follows.
    @ObservationIgnored private var holds = 0
    @ObservationIgnored private var held = false

    // MARK: What the chat reads

    private func metrics() {
        guard let view else { return }
        let beyond = view.contentOffset.y + view.bounds.height - view.adjustedContentInset.bottom - view.contentSize.height
        let near = beyond > -48
        if near != nearEnd { nearEnd = near }
        let inset = view.adjustedContentInset
        let fits = layout.fits
        let atTop = view.contentOffset.y + inset.top < view.bounds.height / 2 && (!following || fits)
        let nearTopNow = holdsRows && atTop
        if nearTopNow != nearTop { nearTop = nearTopNow }
    }

    private func scrolled(_ view: UIScrollView) {
        // The list moved its offset for rows above that settled, before its content size
        // caught up: where the reader is follows once it lays out.
        guard !adjustingOffset, !settingOffset else { return }
        let userMoving = view.isTracking || view.isDragging || view.isDecelerating
        let resizing = (view as? ChatCollectionView)?.resizing == true
        // Scrolled by the reader or by code from outside (a scroll to the top, a driver): it
        // measures ahead only once the list rests again.
        if userMoving || (!inLayout && !resizing) {
            lastMoved = CACurrentMediaTime()
        }
        let beyond = view.contentOffset.y + view.bounds.height - view.adjustedContentInset.bottom - view.contentSize.height
        // Stop following on user scrolling OR external programmatic scrolls (status-bar
        // scrollToTop, accessibility / UI test scroll-into-view), while preserving following
        // across layout/resize passes and animated end jumps.
        if userMoving || (!inLayout && !resizing && !animatingToEnd && !scrollAnimating) {
            following = beyond > -Self.pinned
        }
        if !view.isDragging && !view.isDecelerating { resting = max(0, beyond) }
        let pulled = max(0, beyond - resting)
        if !view.isDragging {
            fromEnd = nil
        } else if fromEnd == nil {
            fromEnd = beyond >= resting - 8
        }
        if view.isDragging, fromEnd == true, pulled >= distance {
            if holding == nil {
                holding = Task { @MainActor [weak self] in
                    try? await Task.sleep(nanoseconds: Self.hold)
                    guard let self, !Task.isCancelled, self.view?.isDragging == true, self.pull >= self.distance else { return }
                    self.crossed?()
                }
            }
        } else {
            holding?.cancel()
            holding = nil
        }
        if pulled != pull { pull = pulled }
        metrics()
    }

    private func rested() {
        guard let view else { return }
        following = view.contentOffset.y >= end - Self.pinned
        measure()
        if following {
            pin()
            restedAtEnd?()
        }
        metrics()
    }

    #if DEBUG
        @ObservationIgnored let probe = PerfProbe()
        /// The height each entry's cell last laid its content out at.
        @ObservationIgnored private var drawnHeights: [String: CGFloat] = [:]

        /// Cells on screen the list placed at a height not measured for them, or whose content
        /// is not as tall as the list placed them: drawing over a neighbor (clipped) or leaving
        /// a gap. A cell whose content has not reported its height yet is measured at the list's
        /// width: one placed, and drawn, at an estimate shorter than its content still counts.
        var staleShown: Int {
            guard let view else { return 0 }
            var count = 0
            for case let cell as ChatBubbleCell in view.visibleCells {
                guard let id = cell.id, let frame = layout.frame(of: id), let drawn = cell.drawnHeight else { continue }
                if !layout.measured(id) || abs(drawn - frame.height) > 1 || abs(cell.frame.height - frame.height) > 1 { count += 1 }
            }
            for case let cell as ChatCell in view.visibleCells {
                guard let id = cell.id, let frame = layout.frame(of: id) else { continue }
                let drawn = drawnHeights[id] ?? cell.fittingHeight(width: view.bounds.width)
                if !layout.measured(id) || abs(drawn - frame.height) > 1 || abs(cell.frame.height - frame.height) > 1 { count += 1 }
            }
            return count
        }
    #endif
}

extension ChatScroll: UICollectionViewDelegate, UICollectionViewDataSourcePrefetching {
    func scrollViewDidScroll(_ scrollView: UIScrollView) { scrolled(scrollView) }

    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate { rested() }
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { rested() }

    func scrollViewDidScrollToTop(_ scrollView: UIScrollView) { rested() }

    func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) {
        scrollAnimating = false
        if let centering, Date.now < centering.until { self.centering!.until = .now.addingTimeInterval(0.5) }
        if animatingToEnd {
            animatingToEnd = false
            following = true
            pin()
            restedAtEnd?()
        }
        measure()
        metrics()
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        revealing = nil
        lastMoved = CACurrentMediaTime()
        animatingToEnd = false
        scrollAnimating = false
        centering = nil
    }

    func collectionView(_ collectionView: UICollectionView, prefetchItemsAt indexPaths: [IndexPath]) {
        let ids = indexPaths.compactMap { layout.ids.indices.contains($0.item) ? layout.ids[$0.item] : nil }
        guard !ids.isEmpty else { return }
        prefetch?(ids)
        // Taken from the end: in the order UIKit asks, the latest ask first.
        let wanted = ids.filter { !layout.measured($0) }
        guard !wanted.isEmpty else { return }
        ahead = Array((ahead + wanted.reversed()).suffix(64))
        premeasurePending = true
        premeasureSoon()
    }
}

/// The chat's collection view: tells the chat each time it lays out.
final class ChatCollectionView: UICollectionView {
    weak var scroll: ChatScroll?
    /// Frame and bounds changes under way, one inside another (a frame sets the bounds):
    /// UIKit moving the offset meanwhile is not the reader scrolling.
    private var resizingDepth = 0
    var resizing: Bool { resizingDepth > 0 }

    override var frame: CGRect {
        get { super.frame }
        set {
            resizingDepth += 1
            defer { resizingDepth -= 1 }
            super.frame = newValue
        }
    }

    override var bounds: CGRect {
        get { super.bounds }
        set {
            resizingDepth += 1
            defer { resizingDepth -= 1 }
            super.bounds = newValue
        }
    }

    /// The list keeps its content clear of the bars and the keyboard by its insets
    /// (`ChatScroll.update`): its cells, wherever they are on screen, have no safe area,
    /// so a row under the status bar is as tall as anywhere else.
    override var safeAreaInsets: UIEdgeInsets { .zero }

    /// Places the cells, then again in the same pass for what the chat changed as they
    /// showed (heights they measured, the offset it keeps at the end): a layout asked for
    /// from inside this one would leave the screen as it was for a frame.
    override func layoutSubviews() {
        MainActor.assumeIsolated {
            guard let scroll else { return super.layoutSubviews() }
            scroll.layingOut {
                super.layoutSubviews()
                for pass in 0..<4 {
                    guard scroll.laidOut(last: pass == 3) else { break }
                    super.layoutSubviews()
                }
            }
            // Rows UIKit draws draw their text as it nears the screen.
            for cell in visibleCells {
                (cell as? ChatBubbleCell)?.reveal(in: self)
            }
            scroll.layAhead()
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { MainActor.assumeIsolated { scroll?.appeared() } }
    }

    /// Whether the chat itself scrolls animated now (`animate(to:)`).
    private var animating = false

    /// UIKit's own corrections, as content shrinking under the offset, land at once:
    /// animated, they would go on moving the list after the chat placed it.
    override func setContentOffset(_ contentOffset: CGPoint, animated: Bool) {
        super.setContentOffset(contentOffset, animated: animated && animating)
    }

    /// Scrolls there animated, as the chat does to an entry or its end.
    func animate(to offset: CGFloat) {
        animating = true
        defer { animating = false }
        setContentOffset(CGPoint(x: 0, y: offset), animated: true)
    }

    override func adjustedContentInsetDidChange() {
        super.adjustedContentInsetDidChange()
        collectionViewLayout.invalidateLayout()
    }
}

/// A chat entry's cell: as tall as its SwiftUI content at the list's width.
final class ChatCell: UICollectionViewCell {
    var id: String?
    /// Its SwiftUI content, laid out by frame: no Auto Layout, which isim's UIKit
    /// solves in seconds for a hosted row.
    private var host: UIHostingController<AnyView>?

    override var safeAreaInsets: UIEdgeInsets { .zero }

    override func prepareForReuse() {
        super.prepareForReuse()
        id = nil
        resized = nil
    }

    /// Where a row's content reports the size it laid out at: the cell showing it.
    final class Sizes {
        var resized: ((CGSize) -> Void)?
    }

    /// A row's content drawn in a host of its own, as a cell shows it or ahead of it
    /// (`ChatScroll.premeasure`), which a cell then shows as it is (`show(built:)`).
    struct Built {
        let host: UIHostingController<AnyView>
        let sizes: Sizes
    }

    private var sizes = Sizes()

    /// A row's content in a host as cells show it: at its own height at the list's width,
    /// which it reports as it lays out, the height of the entry it shows, or a new one
    /// as it changes by itself.
    static func build(_ content: AnyView) -> Built {
        let sizes = Sizes()
        let host = UIHostingController(rootView: hosted(content, sizes))
        // As tall wherever it is on screen, as measured off screen.
        #if !(targetEnvironment(simulator) && arch(x86_64))
            host.safeAreaRegions = []
        #endif
        host.view.backgroundColor = .clear
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        return Built(host: host, sizes: sizes)
    }

    private static func hosted(_ content: AnyView, _ sizes: Sizes) -> AnyView {
        AnyView(
            content.fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGSize.self) { $0.size } action: { [weak sizes] size in sizes?.resized?(size) })
    }

    func show(_ content: AnyView) {
        if let host {
            host.rootView = Self.hosted(content, sizes)
            return
        }
        install(Self.build(content))
    }

    /// Shows a row drawn ahead: its content, laid out already, in place of what the cell drew.
    func show(built: Built) {
        let resized = self.resized
        if let host {
            if host.parent != nil {
                host.willMove(toParent: nil)
                host.removeFromParent()
            }
            host.view.removeFromSuperview()
            self.host = nil
        }
        install(built)
        self.resized = resized
    }

    private func install(_ built: Built) {
        // Content taller than the cell, for the moment until it is measured, never draws over its neighbors.
        clipsToBounds = true
        contentView.clipsToBounds = true
        built.host.view.frame = contentView.bounds
        contentView.addSubview(built.host.view)
        host = built.host
        sizes = built.sizes
        adopt()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        adopt()
    }

    /// The host is a child of the screen's controller, as SwiftUI needs for the sheets,
    /// covers, and dialogs a row presents.
    private func adopt() {
        guard let host, window != nil else { return }
        var responder = next
        while let current = responder, !(current is UIViewController) { responder = current.next }
        let parent = responder as? UIViewController
        guard host.parent !== parent else { return }
        if host.parent != nil {
            host.willMove(toParent: nil)
            host.removeFromParent()
        }
        guard let parent else { return }
        parent.addChild(host)
        host.didMove(toParent: parent)
    }

    func fittingHeight(width: CGFloat) -> CGFloat {
        guard let host else { return 0 }
        let size = host.sizeThatFits(in: CGSize(width: width, height: .greatestFiniteMagnitude))
        // Whole pixels, as SwiftUI lays them out.
        let scale = traitCollection.displayScale > 0 ? traitCollection.displayScale : 3
        return (size.height * scale).rounded() / scale
    }

    /// The list measures its cells itself, as each is drawn (`ChatScroll.laidOut`):
    /// the same on every UIKit, whatever its self-sizing does.
    override func preferredLayoutAttributesFitting(_ attributes: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attributes
    }

    /// Its SwiftUI content laid out at another size: the cell shows another entry,
    /// or its content changed size by itself, as a card it holds opening.
    var resized: ((CGSize) -> Void)? {
        get { sizes.resized }
        set { sizes.resized = newValue }
    }
}

/// A chat's entries one under another, full width, each as tall as it last measured
/// at this width or, never measured, as tall as the entries measured are on average.
/// A chat shorter than the screen sits at its bottom. An entry above what shows that
/// changes height moves the offset with it, so what shows stays put.
final class ChatLayout: UICollectionViewLayout {
    weak var scroll: ChatScroll?
    var ids: [String] = [] {
        didSet {
            index = Dictionary(ids.enumerated().map { ($1, $0) }, uniquingKeysWith: { a, _ in a })
            // A new entry's estimate is fixed as it arrives: one that moved as others are
            // measured would move every entry below it. On the pixel grid, as measured
            // heights are, so the offset moves by whole pixels as it settles.
            let scale = max(collectionView?.traitCollection.displayScale ?? 3, 1)
            let estimate = (estimate * scale).rounded() / scale
            for id in ids where heights[id] == nil && guesses[id] == nil { guesses[id] = estimate }
        }
    }
    private(set) var index: [String: Int] = [:]
    /// Measured heights at `width`, here or as `ChatScroll.cache` holds them.
    private var heights: [String: CGFloat] = [:]
    /// The heights entries not measured yet are taken to have.
    private var guesses: [String: CGFloat] = [:]
    private var measuredTotal: CGFloat = 0
    private var width: CGFloat = 0
    static let spacing: CGFloat = 2
    static let padding: CGFloat = 8
    private var tops: [CGFloat] = []
    private var sizes: [CGFloat] = []
    private var contentHeight: CGFloat = 0
    /// Whether the entries fit on the screen, which then shows them at its bottom.
    private(set) var fits = true

    /// An entry never measured is as tall as the measured are on average.
    var estimate: CGFloat { heights.isEmpty ? 120 : measuredTotal / CGFloat(heights.count) }

    func height(of id: String) -> CGFloat { heights[id] ?? guesses[id] ?? estimate }

    /// Whether an entry was measured at this width.
    func measured(_ id: String) -> Bool { heights[id] != nil }

    func measuredHeight(of id: String) -> CGFloat? { heights[id] }

    /// Takes a measured height; whether it changed.
    @discardableResult func set(_ height: CGFloat, for id: String, above: Bool) -> Bool {
        let old = heights[id]
        // Half a pixel: on a 3x screen a pixel is a third of a point.
        let threshold = 0.5 / max(collectionView?.traitCollection.displayScale ?? 3, 3)
        guard old.map({ abs($0 - height) >= threshold }) ?? true else { return false }
        let was = self.height(of: id)
        seed(height, for: id)
        // Above what shows, the offset moves with the entry.
        if above { shift(by: height - was) }
        return true
    }

    /// Moves the offset with entries above what shows that changed height by this
    /// much, so what shows stays put; not at the end it follows, nor in a chat that fits.
    func shift(by delta: CGFloat) {
        guard delta != 0, let view = collectionView, scroll?.pinsEnd != true, !fits else { return }
        scroll?.adjustingOffset = true
        view.contentOffset.y += delta
        scroll?.adjustingOffset = false
    }

    /// Takes a height measured before, as the list's entries are placed again.
    func seed(_ height: CGFloat, for id: String) {
        measuredTotal += height - (heights[id] ?? 0)
        heights[id] = height
        guesses[id] = nil
    }

    /// An entry to measure again, as it draws something else: as tall as it was until then.
    func unmeasure(_ id: String) {
        guard let height = heights.removeValue(forKey: id) else { return }
        measuredTotal -= height
        guesses[id] = height
    }

    override func prepare() {
        super.prepare()
        guard let view = collectionView else { return }
        if abs(view.bounds.width - width) >= 0.5 {
            width = view.bounds.width
            guesses.merge(heights) { $1 }
            heights = [:]
            measuredTotal = 0
            // Heights measured at this width before.
            if width > 0 { scroll?.seed() }
        }
        let estimate = estimate
        var y = Self.padding
        tops.removeAll(keepingCapacity: true)
        sizes.removeAll(keepingCapacity: true)
        for id in ids {
            let height = heights[id] ?? guesses[id] ?? estimate
            tops.append(y)
            sizes.append(height)
            y += height + Self.spacing
        }
        if !ids.isEmpty { y -= Self.spacing }
        y += Self.padding
        let room = view.bounds.height - view.adjustedContentInset.top - view.adjustedContentInset.bottom
        fits = y <= room
        if fits, room > y {
            // Short: at the bottom of the screen.
            let shift = room - y
            for i in tops.indices { tops[i] += shift }
            y = room
        }
        contentHeight = y
    }

    override var collectionViewContentSize: CGSize { CGSize(width: width, height: contentHeight) }

    func frame(of id: String) -> CGRect? {
        guard let i = index[id], tops.indices.contains(i) else { return nil }
        return CGRect(x: 0, y: tops[i], width: width, height: sizes[i])
    }

    /// The first entry whose bottom is below `y`.
    func first(below y: CGFloat) -> Int? {
        var low = 0, high = tops.count
        while low < high {
            let mid = (low + high) / 2
            if tops[mid] + sizes[mid] <= y { low = mid + 1 } else { high = mid }
        }
        return low < tops.count ? low : nil
    }

    private func attributes(_ i: Int) -> UICollectionViewLayoutAttributes {
        let attributes = UICollectionViewLayoutAttributes(forCellWith: IndexPath(item: i, section: 0))
        attributes.frame = CGRect(x: 0, y: tops[i], width: width, height: sizes[i])
        return attributes
    }

    override func layoutAttributesForElements(in rect: CGRect) -> [UICollectionViewLayoutAttributes]? {
        guard var i = first(below: rect.minY) else { return [] }
        var all: [UICollectionViewLayoutAttributes] = []
        while i < tops.count, tops[i] < rect.maxY {
            all.append(attributes(i))
            i += 1
        }
        return all
    }

    override func layoutAttributesForItem(at indexPath: IndexPath) -> UICollectionViewLayoutAttributes? {
        tops.indices.contains(indexPath.item) ? attributes(indexPath.item) : nil
    }

    override func shouldInvalidateLayout(forBoundsChange newBounds: CGRect) -> Bool {
        guard let view = collectionView else { return false }
        return newBounds.size != view.bounds.size
    }
}

/// The chat's entries in a collection view, with the safe area around them as its insets.
struct ChatListView: UIViewRepresentable {
    let scroll: ChatScroll
    let items: [ChatItem]
    let insets: EdgeInsets
    let render: (ChatItem) -> AnyView
    /// The common rows UIKit draws, and what their taps and menus do.
    var native: (ChatItem) -> ChatBubble.Row? = { _ in nil }
    var actions: ChatBubble.Actions? = nil

    func makeUIView(context: Context) -> ChatCollectionView { scroll.make() }

    func updateUIView(_ view: ChatCollectionView, context: Context) {
        var environment = context.environment
        environment.chatScroll = scroll
        scroll.update(items: items, insets: insets, environment: environment, render: render, native: native, actions: actions)
    }
}

/// The ID of the chat's entry a row is drawn for.
private struct ChatRowIDKey: EnvironmentKey {
    static let defaultValue: String? = nil
}

extension EnvironmentValues {
    var chatRowID: String? {
        get { self[ChatRowIDKey.self] }
        set { self[ChatRowIDKey.self] = newValue }
    }
}

/// The open chat's list, for rows the reader opens and closes.
private struct ChatScrollKey: EnvironmentKey {
    static let defaultValue: ChatScroll? = nil
}

extension EnvironmentValues {
    var chatScroll: ChatScroll? {
        get { self[ChatScrollKey.self] }
        set { self[ChatScrollKey.self] = newValue }
    }
}

#if DEBUG
    /// The open chat's frames, for UI tests and measurements (`MUX_FRAME_PROBE=1`):
    /// frames a following chat at rest showed away from its end, frames with part of
    /// the screen holding no cell, and frames the main thread missed.
    @MainActor
    final class PerfProbe {
        static let on = ProcessInfo.processInfo.environment["MUX_FRAME_PROBE"] == "1"
        /// The chat's bodies worked out, lists updated, and entries drawn again; cells
        /// measured, entries measured ahead off screen, and heights taken from the cache.
        static var counts = (bodies: 0, updates: 0, applies: 0, reconfigured: 0, measured: 0, premeasured: 0, hits: 0)
        private weak var scroll: ChatScroll?
        private var away = (committed: 0, shown: 0)
        private var mostAway: CGFloat = 0
        private var showedEnd = false
        private var before = 0
        private var blank = (count: 0, run: 0, longestRun: 0)
        /// Frames a cell on screen drew at another height than the list placed it at, and the most at once.
        private var stale = (frames: 0, most: 0)
        private var blankSince: CFTimeInterval?
        private var longestBlank: CFTimeInterval = 0
        private var hitches = (count: 0, total: 0.0, most: 0.0, frames: 0, first: 0.0, last: 0.0)
        /// Main-thread time spent between display frames, past what waiting took.
        private var observer: CFRunLoopObserver?
        private var link: CADisplayLink?
        /// When the list first showed rows, after it was made.
        private var made = CACurrentMediaTime()
        private var firstRows: CFTimeInterval?
        /// Main-thread time spent awake, from each wake to its next wait.
        private var busy: CFTimeInterval = 0
        private var woke: CFTimeInterval?
        private var wakeObserver: CFRunLoopObserver?

        var frames: String {
            String(
                format: "away committed %d shown %d most %.1f before %d blank %d longest %d ms %d frames attaches 1 hitches %d total %d ms most %d ms frames %d over %d ms first %d ms",
                away.committed, away.shown, mostAway, before, blank.count, Int(longestBlank * 1000), blank.longestRun,
                hitches.count, Int(hitches.total * 1000), Int(hitches.most * 1000), hitches.frames,
                Int((hitches.last - hitches.first) * 1000), Int((firstRows.map { $0 - made } ?? -0.001) * 1000))
                + String(format: " busy %d ms bodies %d updates %d applies %d redrawn %d", Int(busy * 1000),
                    Self.counts.bodies, Self.counts.updates, Self.counts.applies, Self.counts.reconfigured)
                + String(format: " measured %d premeasured %d hits %d", Self.counts.measured, Self.counts.premeasured, Self.counts.hits)
                + String(format: " stale %d most %d hz %d", stale.frames, stale.most, UIScreen.main.maximumFramesPerSecond)
        }

        func watch(_ scroll: ChatScroll) {
            guard observer == nil else { return }
            self.scroll = scroll
            made = CACurrentMediaTime()
            let observer = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, true, 2_100_000) {
                [weak self] observer, _ in
                MainActor.assumeIsolated {
                    guard let self else { return CFRunLoopObserverInvalidate(observer) }
                    self.check(shown: false)
                }
            }
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
            self.observer = observer
            let wake = CFRunLoopObserverCreateWithHandler(
                nil, CFRunLoopActivity.afterWaiting.rawValue | CFRunLoopActivity.beforeWaiting.rawValue, true, 0
            ) { [weak self] observer, activity in
                MainActor.assumeIsolated {
                    guard let self else { return CFRunLoopObserverInvalidate(observer) }
                    let now = CACurrentMediaTime()
                    if activity == .afterWaiting {
                        self.woke = now
                    } else if let woke = self.woke {
                        self.busy += now - woke
                        self.woke = nil
                    }
                }
            }
            CFRunLoopAddObserver(CFRunLoopGetMain(), wake, .commonModes)
            wakeObserver = wake
            if let seconds = ProcessInfo.processInfo.environment["MUX_PERF_SCROLL"].flatMap(Double.init) { drive(seconds) }
            let link = CADisplayLink(target: Target(self), selector: #selector(Target.tick(_:)))
            // Every frame a 120 Hz screen shows.
            link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
            link.add(to: .main, forMode: .common)
            self.link = link
            if ProcessInfo.processInfo.environment["MUX_PERF_PRINT"] == "1" {
                let url = FileManager.default.temporaryDirectory.appendingPathComponent("perf-probe.log")
                if !FileManager.default.fileExists(atPath: url.path) { FileManager.default.createFile(atPath: url.path, contents: nil) }
                let file = try? FileHandle(forWritingTo: url)
                Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] timer in
                    MainActor.assumeIsolated {
                        guard let self, self.scroll != nil, let file else { return timer.invalidate() }
                        file.seekToEndOfFile()
                        file.write(Data("PERF probe \(Date().timeIntervalSince1970) \(self.frames)\n".utf8))
                    }
                }
            }
        }

        /// Scrolls the chat as a reader flicking through it would, without touches or UI tests:
        /// up at 2,400 points a second for `seconds`, then down to the end as fast; each step
        /// is marked in the probe's log.
        private func drive(_ seconds: Double) {
            Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: 6_000_000_000)
                guard let scroll = self?.scroll, let view = scroll.view else { return }
                self?.mark("up")
                scroll.release()
                // A step a frame of the screen's fastest rate.
                let rate = Double(max(view.window?.screen.maximumFramesPerSecond ?? 60, 60))
                let speed = CGFloat(2400 / rate)
                let frame = UInt64(1_000_000_000 / rate)
                var start = Date()
                while Date().timeIntervalSince(start) < seconds, view.contentOffset.y > -view.adjustedContentInset.top {
                    view.contentOffset.y = max(view.contentOffset.y - speed, -view.adjustedContentInset.top)
                    try? await Task.sleep(nanoseconds: frame)
                }
                self?.mark("down")
                start = Date()
                while Date().timeIntervalSince(start) < seconds * 2, view.contentOffset.y < scroll.end - 1 {
                    view.contentOffset.y = min(view.contentOffset.y + speed, scroll.end)
                    try? await Task.sleep(nanoseconds: frame)
                }
                scroll.follow()
                self?.mark("done")
            }
        }

        private func mark(_ step: String) {
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("perf-probe.log")
            guard let file = try? FileHandle(forWritingTo: url) else { return }
            file.seekToEndOfFile()
            file.write(Data("PERF mark \(step) \(Date().timeIntervalSince1970) \(frames)\n".utf8))
        }

        private final class Target: NSObject {
            weak var probe: PerfProbe?
            init(_ probe: PerfProbe) { self.probe = probe }
            @objc func tick(_ link: CADisplayLink) {
                MainActor.assumeIsolated {
                    guard let probe else { return link.invalidate() }
                    guard probe.scroll != nil else {
                        if let observer = probe.observer { CFRunLoopObserverInvalidate(observer) }
                        return link.invalidate()
                    }
                    probe.check(shown: true)
                    probe.checkBlank()
                    probe.checkStale()
                    probe.checkHitch(link)
                }
            }
        }

        private func check(shown: Bool) {
            guard let scroll, let view = scroll.view, scroll.holdsRows, scroll.pinsEnd, view.window != nil else { return }
            let end = scroll.end
            guard end > -view.adjustedContentInset.top else { return }
            let distance = abs(end - view.contentOffset.y)
            if shown, !showedEnd, distance > 1 { before += 1 }
            if distance <= 1 {
                showedEnd = true
                return
            }
            guard showedEnd else { return }
            if shown { away.shown += 1 } else { away.committed += 1 }
            mostAway = max(mostAway, distance)
        }

        private func checkBlank() {
            guard let scroll, let view = scroll.view, scroll.holdsRows, view.window != nil else { return }
            let now = CACurrentMediaTime()
            let visible = view.visibleCells.map(\.frame).filter { $0.height > 0 }.sorted { $0.minY < $1.minY }
            var y = max(view.contentOffset.y + view.adjustedContentInset.top, 0)
            let bottom = min(view.contentOffset.y + view.bounds.height - view.adjustedContentInset.bottom, view.contentSize.height)
            var gap = visible.isEmpty
            for frame in visible where frame.maxY > y && frame.minY < bottom {
                if frame.minY > y + 160 { gap = true }
                y = frame.maxY
            }
            if y < bottom - 160 { gap = true }
            if !gap, firstRows == nil { firstRows = now }
            if gap {
                blank.count += 1
                blank.run += 1
                blank.longestRun = max(blank.longestRun, blank.run)
                let since = blankSince ?? now
                blankSince = since
                longestBlank = max(longestBlank, now - since)
            } else {
                blank.run = 0
                blankSince = nil
            }
        }

        private func checkStale() {
            guard let scroll, scroll.view?.window != nil else { return }
            let count = scroll.staleShown
            guard count > 0 else { return }
            stale.frames += 1
            stale.most = max(stale.most, count)
        }

        private func checkHitch(_ link: CADisplayLink) {
            let period = link.targetTimestamp - link.timestamp
            if hitches.frames > 0, period > 0 {
                let late = link.timestamp - hitches.last - period
                if late > period / 2 {
                    hitches.count += 1
                    hitches.total += late
                    hitches.most = max(hitches.most, late)
                }
            } else {
                hitches.first = link.timestamp
            }
            hitches.frames += 1
            hitches.last = link.timestamp
        }
    }
#endif

