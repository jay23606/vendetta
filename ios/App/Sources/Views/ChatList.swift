import QuartzCore
import SwiftUI
import UIKit
import os

/// One entry of a chat's list: a row of messages with what draws around it, or a
/// line above or below the rows. Its look is all it draws from: an entry whose look
/// is unchanged is never drawn again.
struct ChatItem: Equatable {
    let id: String
    let look: Look

    enum Look: Equatable {
        case row(ChatView.RowLook)
        /// Any other entry, drawn by the chat from its state; what it shows, as text.
        case line(String)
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

    /// The list, its layout, and what it draws.
    @ObservationIgnored private(set) var view: ChatCollectionView?
    @ObservationIgnored let layout = ChatLayout()
    @ObservationIgnored private var source: UICollectionViewDiffableDataSource<Int, String>?
    @ObservationIgnored private(set) var items: [ChatItem] = []
    @ObservationIgnored private var looks: [String: ChatItem.Look] = [:]
    @ObservationIgnored private var render: (ChatItem) -> AnyView = { _ in AnyView(EmptyView()) }
    @ObservationIgnored private var environment = EnvironmentValues()
    /// What the environment last drew with that cells take from it.
    @ObservationIgnored private var drawnWith: (ColorScheme, DynamicTypeSize)?

    /// Entries drawn since they were last measured.
    @ObservationIgnored private var dirty = Set<String>()
    /// What each entry drew when it was last measured.
    @ObservationIgnored private var measuredLooks: [String: ChatItem.Look] = [:]
    @ObservationIgnored private var measuring = false

    /// An entry's content changed size by itself: measured once the list lays out.
    private func redraw(_ id: String) {
        dirty.insert(id)
        view?.setNeedsLayout()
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
        source = UICollectionViewDiffableDataSource(collectionView: view) { view, path, id in
            view.dequeueConfiguredReusableCell(using: cells, for: path, item: id)
        }
        self.view = view
        apply(items, reconfiguring: [])
        #if DEBUG
            if PerfProbe.on { probe.watch(self) }
        #endif
        return view
    }

    private func configure(_ cell: ChatCell, _ id: String) {
        guard let look = looks[id] else { return }
        let item = ChatItem(id: id, look: look)
        let content = render(item)
        let environment = environment
        cell.id = id
        // Measured as it draws now already, as a row scrolled back to: not again.
        if measuredLooks[id] != look || !layout.measured(id) { dirty.insert(id) }
        cell.resized = { [weak self] in self?.redraw(id) }
        // A row under the status bar is as tall as anywhere: the list keeps clear of the bars itself.
        cell.show(AnyView(content.environment(\.self, environment).id(id).ignoresSafeArea()))
    }

    /// The chat's entries as it now draws them, the safe area around them, and its environment.
    func update(
        items new: [ChatItem], insets: EdgeInsets, environment: EnvironmentValues, render: @escaping (ChatItem) -> AnyView
    ) {
        #if DEBUG
            PerfProbe.counts.updates += 1
        #endif
        self.render = render
        self.environment = environment
        let traits = (environment.colorScheme, environment.dynamicTypeSize)
        let redraw = drawnWith.map { $0 != traits } ?? false
        drawnWith = traits
        if let view {
            let inset = UIEdgeInsets(top: insets.top, left: 0, bottom: insets.bottom, right: 0)
            if view.contentInset != inset {
                view.contentInset = inset
                view.verticalScrollIndicatorInsets = inset
            }
        }
        if redraw { layout.forget() }
        guard redraw || new != items else { return }
        var changed: [String] = []
        if redraw {
            changed = new.map(\.id).filter { looks[$0] != nil }
        } else {
            for item in new where looks[item.id] != nil && looks[item.id] != item.look { changed.append(item.id) }
        }
        apply(new, reconfiguring: changed)
    }

    private func apply(_ new: [ChatItem], reconfiguring changed: [String]) {
        // One entry per ID, as the list needs.
        var seen = Set<String>()
        let unique = new.filter { seen.insert($0.id).inserted }
        guard let view, let source else {
            items = unique
            looks = Dictionary(unique.map { ($0.id, $0.look) }, uniquingKeysWith: { a, _ in a })
            return
        }
        view.layoutIfNeeded()
        let anchor = pinsEnd ? nil : topRow()
        items = unique
        looks = Dictionary(unique.map { ($0.id, $0.look) }, uniquingKeysWith: { a, _ in a })
        layout.ids = unique.map(\.id)
        var snapshot = NSDiffableDataSourceSnapshot<Int, String>()
        snapshot.appendSections([0])
        snapshot.appendItems(layout.ids)
        let kept = changed.filter { seen.contains($0) }
        #if DEBUG
            PerfProbe.counts.applies += 1
            PerfProbe.counts.reconfigured += kept.count
        #endif
        if !kept.isEmpty { snapshot.reconfigureItems(kept) }
        UIView.performWithoutAnimation {
            source.apply(snapshot, animatingDifferences: false)
            view.layoutIfNeeded()
            if let anchor { restore(anchor) } else if pinsEnd { pin() }
        }
        if let pending, layout.index[pending.id] != nil {
            self.pending = nil
            scroll(to: pending.id, center: pending.center, animated: pending.animated)
        }
        metrics()
    }

    /// Measures the entries drawn since they were last measured, those laid out: their
    /// heights settle, the offset moving with those above what shows, and the list lays
    /// out again for them.
    private func measureDrawn() {
        guard !dirty.isEmpty, !measuring, let view else { return }
        measuring = true
        defer { measuring = false }
        for _ in 0..<3 {
            let ids = Array(dirty)
            dirty.removeAll()
            guard measure(ids, now: false) else { return }
            layout.invalidateLayout()
            view.layoutIfNeeded()
            if dirty.isEmpty { return }
        }
    }

    /// Measures the cells of these entries that are laid out, as they draw now.
    @discardableResult func measure(_ ids: [String]? = nil, now: Bool = true) -> Bool {
        // Not laid out yet: nothing to measure at.
        guard let view, view.bounds.width > 0 else { return false }
        let wanted = ids.map(Set.init)
        var changed = false
        for case let cell as ChatCell in view.visibleCells {
            // Only a cell showing its entry where the list has it: one on its way out keeps the ID it had.
            guard let id = cell.id, wanted?.contains(id) ?? true, let path = view.indexPath(for: cell),
                layout.ids.indices.contains(path.item), layout.ids[path.item] == id
            else { continue }
            let height = cell.fittingHeight(width: view.bounds.width)
            measuredLooks[id] = looks[id]
            if layout.set(height, for: id, above: aboveTop(id)) { changed = true }
        }
        if changed && now {
            layout.invalidateLayout()
            view.layoutIfNeeded()
        }
        return changed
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
        if abs(view.contentOffset.y - target) >= 0.5 / scale { view.contentOffset.y = target }
    }

    private var top: CGFloat { -(view?.adjustedContentInset.top ?? 0) }

    /// The offset of the very end.
    var end: CGFloat {
        guard let view else { return 0 }
        return max(view.contentSize.height + view.adjustedContentInset.bottom - view.bounds.height, top)
    }

    /// Whether a change of size keeps the end at the bottom now.
    var pinsEnd: Bool {
        guard following, let view else { return false }
        return Date.now >= heldUntil && !view.isDragging && !view.isDecelerating && !animatingToEnd
    }

    private func pin() { set(end) }

    /// The list laid out again, as its size, insets, or content changed.
    func laidOut() {
        measureDrawn()
        if pinsEnd {
            pin()
        } else if let centering, let view, Date.now < centering.until, !scrollAnimating, !view.isDragging, !view.isDecelerating,
            let target = target(of: centering.id, center: centering.center)
        {
            set(target)
        }
        metrics()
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
        // Measured again as the row redraws, and once its animation ends.
        for delay in [0.05, 0.4, 1.05] {
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                guard let self else { return }
                self.measure()
                if Date.now >= self.heldUntil, let view = self.view, !view.isDragging, !view.isDecelerating {
                    self.following = view.contentOffset.y >= self.end - Self.pinned
                }
            }
        }
    }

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
        let beyond = view.contentOffset.y + view.bounds.height - view.adjustedContentInset.bottom - view.contentSize.height
        // Only the reader's own scrolling changes what they follow.
        if view.isDragging || view.isDecelerating { following = beyond > -Self.pinned }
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
    #endif
}

extension ChatScroll: UICollectionViewDelegate, UICollectionViewDataSourcePrefetching {
    func scrollViewDidScroll(_ scrollView: UIScrollView) { scrolled(scrollView) }

    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate { rested() }
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { rested() }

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
        animatingToEnd = false
        scrollAnimating = false
        centering = nil
    }

    func collectionView(_ collectionView: UICollectionView, prefetchItemsAt indexPaths: [IndexPath]) {
        let ids = indexPaths.compactMap { layout.ids.indices.contains($0.item) ? layout.ids[$0.item] : nil }
        if !ids.isEmpty { prefetch?(ids) }
    }
}

/// The chat's collection view: tells the chat each time it lays out.
final class ChatCollectionView: UICollectionView {
    weak var scroll: ChatScroll?

    /// The list keeps its content clear of the bars and the keyboard by its insets
    /// (`ChatScroll.update`): its cells, wherever they are on screen, have no safe area,
    /// so a row under the status bar is as tall as anywhere else.
    override var safeAreaInsets: UIEdgeInsets { .zero }

    override func layoutSubviews() {
        super.layoutSubviews()
        MainActor.assumeIsolated { scroll?.laidOut() }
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
    private var host: Host?

    override var safeAreaInsets: UIEdgeInsets { .zero }

    override func prepareForReuse() {
        super.prepareForReuse()
        id = nil
        resized = nil
    }

    func show(_ content: AnyView) {
        if let host {
            host.rootView = content
            return
        }
        let host = Host(rootView: content)
        host.cell = self
        host.sizingOptions = .preferredContentSize
        host.view.backgroundColor = .clear
        host.view.frame = contentView.bounds
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        contentView.addSubview(host.view)
        self.host = host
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

    /// Its SwiftUI content changed size by itself, as a card it holds opening.
    var resized: (() -> Void)?

    final class Host: UIHostingController<AnyView> {
        weak var cell: ChatCell?

        override var preferredContentSize: CGSize {
            didSet { if preferredContentSize.height != oldValue.height { cell?.resized?() } }
        }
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
            // measured would move every entry below it.
            let estimate = estimate
            for id in ids where heights[id] == nil && guesses[id] == nil { guesses[id] = estimate }
        }
    }
    private(set) var index: [String: Int] = [:]
    /// Measured heights at `width`.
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

    /// Takes a measured height; whether it changed.
    @discardableResult func set(_ height: CGFloat, for id: String, above: Bool) -> Bool {
        let old = heights[id]
        // Half a pixel: on a 3x screen a pixel is a third of a point.
        let threshold = 0.5 / max(collectionView?.traitCollection.displayScale ?? 3, 3)
        guard old.map({ abs($0 - height) >= threshold }) ?? true else { return false }
        let was = self.height(of: id)
        measuredTotal += height - (old ?? 0)
        heights[id] = height
        guesses[id] = nil
        // Above what shows, the offset moves with the entry.
        if above, let view = collectionView, scroll?.pinsEnd != true, !fits {
            view.contentOffset.y += height - was
        }
        return true
    }

    /// Every height measured again, as after the text size changed.
    func forget() {
        guesses.merge(heights) { $1 }
        heights = [:]
        measuredTotal = 0
        invalidateLayout()
    }

    override func prepare() {
        super.prepare()
        guard let view = collectionView else { return }
        if abs(view.bounds.width - width) >= 0.5 {
            width = view.bounds.width
            guesses.merge(heights) { $1 }
            heights = [:]
            measuredTotal = 0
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

    func makeUIView(context: Context) -> ChatCollectionView { scroll.make() }

    func updateUIView(_ view: ChatCollectionView, context: Context) {
        var environment = context.environment
        environment.chatScroll = scroll
        scroll.update(items: items, insets: insets, environment: environment, render: render)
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
        /// The chat's bodies worked out, lists updated, and entries drawn again.
        static var counts = (bodies: 0, updates: 0, applies: 0, reconfigured: 0)
        private weak var scroll: ChatScroll?
        private var away = (committed: 0, shown: 0)
        private var mostAway: CGFloat = 0
        private var showedEnd = false
        private var before = 0
        private var blank = (count: 0, run: 0, longestRun: 0)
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
                let speed: CGFloat = 2400 / 60
                var start = Date()
                while Date().timeIntervalSince(start) < seconds, view.contentOffset.y > -view.adjustedContentInset.top {
                    view.contentOffset.y = max(view.contentOffset.y - speed, -view.adjustedContentInset.top)
                    try? await Task.sleep(nanoseconds: 16_666_666)
                }
                self?.mark("down")
                start = Date()
                while Date().timeIntervalSince(start) < seconds * 2, view.contentOffset.y < scroll.end - 1 {
                    view.contentOffset.y = min(view.contentOffset.y + speed, scroll.end)
                    try? await Task.sleep(nanoseconds: 16_666_666)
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

