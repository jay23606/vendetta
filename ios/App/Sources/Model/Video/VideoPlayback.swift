import AVFoundation
import AVKit
import Foundation
import VendettaKit
import Observation

// MARK: Playback

/// One video's player: streams from its grant, asks again quietly when the
/// grant runs out or the server forgets it, and resumes where it was.
@MainActor
@Observable
final class VideoPlayback {
    enum Phase: Equatable {
        case loading
        case ready
        /// Removed from Vendetta: it never comes back.
        case gone(String)
        case failed(String)
    }

    let blob: Blob
    @ObservationIgnored let player = AVPlayer()
    private(set) var phase: Phase = .loading
    /// Seconds.
    private(set) var time: Double = 0
    private(set) var duration: Double
    private(set) var playing = false
    private(set) var rate: Float = 1
    var muted = false {
        didSet { player.isMuted = muted }
    }
    /// Frames per second, once the video is loaded.
    private(set) var fps: Double = 30
    private(set) var asset: AVURLAsset?

    @ObservationIgnored private weak var model: AppModel?
    @ObservationIgnored private var observer: Any?
    @ObservationIgnored private var refresh: Task<Void, Never>?
    @ObservationIgnored private var status: NSKeyValueObservation?
    @ObservationIgnored private var waiting: NSKeyValueObservation?
    @ObservationIgnored private var ended: NSObjectProtocol?
    @ObservationIgnored private var retries = 0
    @ObservationIgnored private var loading: Task<Void, Never>?
    /// One more each stop: a load begun before a stop never lands after it.
    @ObservationIgnored private var generation = 0
    /// The URL it streams from, while it isn't playing a kept copy.
    @ObservationIgnored private(set) var streaming: URL?
    /// Playing a kept copy, which the cache then keeps.
    @ObservationIgnored private var playsCopy = false
    /// Whether a load gives the player its item, or only reads the asset until it plays.
    @ObservationIgnored private var wantsItem = false
    /// How many times it asked for its video: tests read it.
    @ObservationIgnored private(set) var loads = 0
    /// Held while the owner drags the scrubber, so the time doesn't jump back.
    @ObservationIgnored var scrubbing = false
    /// A seek asked before the item could take one, the latest only: a
    /// seek before an item is ready is refused by the player.
    @ObservationIgnored private(set) var pendingSeek: (seconds: Double, exact: Bool)?

    private var ready: Bool { player.currentItem?.status == .readyToPlay }

    init(blob: Blob, muted: Bool = false) {
        self.blob = blob
        self.duration = Double(blob.durationMs ?? 0) / 1000
        self.muted = muted
        player.isMuted = muted
        player.actionAtItemEnd = .pause
    }

    /// Watches the time of the item just set: an observer added before there
    /// was one does not fire everywhere.
    private func observe() {
        if let observer { player.removeTimeObserver(observer) }
        observer = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 30), queue: .main) { [weak self] time in
            MainActor.assumeIsolated { self?.tick(time) }
        }
    }

    /// Lets go of the player when its view goes.
    /// Lets go of the item, its observers, and its refresh; `start` loads it again.
    func stop() {
        generation += 1
        loading = nil
        refresh?.cancel()
        refresh = nil
        player.pause()
        playing = false
        SoundFocus.release(self)
        if let ended { NotificationCenter.default.removeObserver(ended) }
        ended = nil
        if let observer { player.removeTimeObserver(observer) }
        observer = nil
        status = nil
        waiting = nil
        if streaming != nil, model?.videoCache.isHeld(blob.id) == true { model?.videoCache.hold(blob.id, false) }
        pendingSeek = nil
        player.replaceCurrentItem(with: nil)
        asset = nil
        streaming = nil
        if playsCopy { model?.videoCache.closed(blob.id) }
        playsCopy = false
        wantsItem = false
        phase = .loading
    }

    var durationMs: Int { Int((duration * 1000).rounded()) }
    var timeMs: Int { Int((time * 1000).rounded()) }

    /// Loads the video and, with `play`, starts it at `at` seconds. Without
    /// `item` only its asset loads, for frames: the player gets its item when it plays.
    func start(model: AppModel, at: Double = 0, play: Bool = false, item: Bool = true) async {
        self.model = model
        if item { wantsItem = true }
        // Loaded, or loading for someone else (an inline tile just tapped): join it, never ask again.
        if asset == nil, let loading {
            await loading.value
        }
        guard asset == nil else {
            if play { self.play() }
            return
        }
        // Asked to play: said now, so a sound started while the URL comes pauses
        // this one, and it doesn't start over it when the URL arrives.
        if play { self.play() }
        let task = Task { await load(at: at, play: play, fresh: false) }
        loading = task
        await task.value
        loading = nil
    }

    /// The owner's Try Again: a fresh start, whatever failed before.
    func retry(model: AppModel) async {
        let at = time
        let wasPlaying = playing
        stop()
        retries = 0
        await start(model: model, at: at, play: wasPlaying)
    }

    private func load(at: Double, play: Bool, fresh: Bool) async {
        loads += 1
        let generation = self.generation
        guard let model else { return }
        // Kept whole on this device: no request, no stream.
        if !fresh, let file = model.videoCache.file(blob) {
            if streaming != nil, model.videoCache.isHeld(blob.id) { model.videoCache.hold(blob.id, false) }
            streaming = nil
            if !playsCopy { model.videoCache.opened(blob.id) }
            playsCopy = true
            open(AVURLAsset(url: file), at: at, play: play)
            return
        }
        let grant = await model.media(blob.id, fresh: fresh)
        guard generation == self.generation else { return }
        switch grant {
        case .gone(let message):
            phase = .gone(message)
            player.replaceCurrentItem(with: nil)
            return
        case .refused(let message):
            if phase == .loading || asset == nil { phase = .failed(message) }
            return
        case .url(let url, let expires):
            streaming = url
            open(AVURLAsset(url: url), at: at, play: play)
            scheduleRefresh(expires)
        }
    }

    /// Played: kept whole for next time, downloaded beside the stream. A
    /// player already open goes on streaming; the next one plays the copy.
    private func keepCopy() {
        guard playing, let streaming, let model else { return }
        let id = blob.id
        model.videoCache.keep(blob, from: streaming) { [weak model] in await model?.media(id, fresh: true).url }
    }

    /// Whether the stream is short of data: the copy's download waits meanwhile.
    private func starving(_ waiting: Bool) {
        guard streaming != nil, let model else { return }
        if waiting != model.videoCache.isHeld(blob.id) { model.videoCache.hold(blob.id, waiting) }
    }

    private func open(_ asset: AVURLAsset, at: Double, play: Bool) {
        self.asset = asset
        // Asked to play before its URL came.
        keepCopy()
        // Plays only if it still means to: another sound may have paused it meanwhile.
        if wantsItem || playing || player.currentItem != nil {
            attach(asset, at: at)
        } else {
            time = at
        }
        if playing { self.play() }
        Task { [weak self] in
            if let seconds = try? await asset.load(.duration).seconds, seconds.isFinite, seconds > 0 {
                self?.duration = seconds
            }
            if let track = try? await asset.loadTracks(withMediaType: .video).first,
                let rate = try? await track.load(.nominalFrameRate), rate > 0
            {
                self?.fps = Double(rate)
            }
        }
    }

    /// Gives the player an item over the asset, at `at` seconds.
    private func attach(_ asset: AVURLAsset, at: Double) {
        wantsItem = true
        let item = AVPlayerItem(asset: asset)
        watch(item)
        player.replaceCurrentItem(with: item)
        observe()
        awaitReady(item)
        if at > 0 { seek(to: at, exact: true) }
    }

    private func watch(_ item: AVPlayerItem) {
        waiting = player.observe(\.timeControlStatus, options: [.new]) { [weak self] player, _ in
            let waiting = player.timeControlStatus == .waitingToPlayAtSpecifiedRate
            Task { @MainActor in self?.starving(waiting) }
        }
        status = item.observe(\.status, options: [.new]) { [weak self] item, _ in
            let failed = item.status == .failed
            let ready = item.status == .readyToPlay
            Task { @MainActor in
                guard let self, self.player.currentItem === item else { return }
                if ready {
                    self.phase = .ready
                    self.retries = 0
                } else if failed {
                    await self.recover()
                }
            }
        }
        if let ended { NotificationCenter.default.removeObserver(ended) }
        ended = NotificationCenter.default.addObserver(forName: AVPlayerItem.didPlayToEndTimeNotification, object: item, queue: .main) {
            [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.playing = false
                SoundFocus.release(self)
            }
        }
    }

    /// Marks the item ready, and starts it if the owner asked to play, once
    /// it can: a paused player's time observer is quiet until then.
    private func awaitReady(_ item: AVPlayerItem) {
        Task { [weak self] in
            for _ in 0..<600 {
                guard let self, self.player.currentItem === item else { return }
                switch item.status {
                case .readyToPlay:
                    self.becameReady()
                    return
                case .failed:
                    await self.recover()
                    return
                default:
                    try? await Task.sleep(nanoseconds: 100_000_000)
                }
            }
        }
    }

    /// The item can take seeks and play: the seek asked meanwhile, then play if asked.
    private func becameReady() {
        if phase == .loading { phase = .ready }
        retries = 0
        if let pending = pendingSeek {
            pendingSeek = nil
            let tolerance = pending.exact ? CMTime.zero : CMTime(seconds: 0.25, preferredTimescale: 600)
            player.seek(to: VideoFrames.time(pending.seconds), toleranceBefore: tolerance, toleranceAfter: tolerance) { _ in }
        }
        if playing, !atEnd {
            player.play()
            if rate != 1 { player.rate = rate }
        }
    }

    /// A refused or expired URL: ask again quietly and go on where it was.
    private func recover() async {
        guard retries < 3 else {
            phase = .failed("This video can't be played right now.")
            return
        }
        retries += 1
        let resume = time
        let wasPlaying = playing
        // A kept copy that won't play goes; the stream takes over.
        if streaming == nil, asset?.url.isFileURL == true { model?.videoCache.drop(blob.id) }
        model?.dropGrant(blob.id)
        await load(at: resume, play: wasPlaying, fresh: true)
    }

    private func scheduleRefresh(_ expires: Date) {
        refresh?.cancel()
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let wait = Double(mediaRefreshDelay(expiresMs: Int64(expires.timeIntervalSince1970 * 1000), nowMs: now)) / 1000
        refresh = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
            guard !Task.isCancelled, let self else { return }
            await self.load(at: self.time, play: self.playing, fresh: true)
        }
    }

    private func tick(_: CMTime) {
        // The player's own time: the observer's argument is not always it.
        let now = player.currentTime().seconds
        // Until a waiting seek lands, the time is where it goes.
        if !scrubbing, pendingSeek == nil, now.isFinite { self.time = now }
        if phase == .loading, ready { becameReady() }
        if playing, atEnd, player.timeControlStatus == .paused { playing = false }
        // Playing is the owner's intent: a player asked before it was ready starts once it is.
        if playing, player.timeControlStatus == .paused, player.currentItem?.status == .readyToPlay, !atEnd {
            player.play()
            if rate != 1 { player.rate = rate }
        }
        if player.currentItem?.status == .failed, phase != .loading { Task { await recover() } }
    }

    private var atEnd: Bool { duration > 0 && time >= duration - 0.05 }

    func play() {
        // Gone: nothing to play, and nothing else should pause for it.
        if case .gone = phase { return }
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        if atEnd { seek(to: 0, exact: true) }
        // Loaded for its frames only: the item comes now.
        if player.currentItem == nil, let asset { attach(asset, at: time) }
        playing = true
        SoundFocus.claim(self) { [weak self] in self?.pause() }
        keepCopy()
        // Until the item is ready, the next tick starts it.
        guard player.currentItem?.status == .readyToPlay else { return }
        player.play()
        if rate != 1 { player.rate = rate }
    }

    func pause() {
        player.pause()
        playing = false
        SoundFocus.release(self)
    }

    func toggle() { playing ? pause() : play() }

    func setRate(_ rate: Float) {
        self.rate = rate
        if playing { player.rate = rate }
    }

    /// Seeks to seconds; `exact` lands on that frame, else the nearest key frame
    /// while dragging.
    func seek(to seconds: Double, exact: Bool) {
        let target = min(max(0, seconds), duration > 0 ? duration : seconds)
        time = target
        guard ready else {
            pendingSeek = (target, exact)
            return
        }
        pendingSeek = nil
        let cm = VideoFrames.time(target)
        let tolerance = exact ? CMTime.zero : CMTime(seconds: 0.25, preferredTimescale: 600)
        player.seek(to: cm, toleranceBefore: tolerance, toleranceAfter: tolerance) { _ in }
    }

    /// One frame forward or back, paused.
    func step(_ frames: Int) {
        pause()
        if ready, let item = player.currentItem, frames > 0 ? item.canStepForward : item.canStepBackward {
            item.step(byCount: frames)
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: 80_000_000)
                guard let self else { return }
                let now = self.player.currentTime().seconds
                if now.isFinite { self.time = now }
            }
        } else {
            seek(to: time + Double(frames) / fps, exact: true)
        }
    }
}

/// The marks editor's playing. It plays the video shown from where the
/// owner stands, and pauses on the frame showing, read exactly before
/// anything marks it: a mark lands on the picture the owner sees.
@MainActor
@Observable
final class EditorPlayer {
    /// Playing here, until a pause has landed on its frame.
    private(set) var live = false
    /// Pausing: the frame shown is being read.
    private(set) var settling = false
    /// The owner turned the sound off; else it plays with sound, as in the chat.
    var soundOff = false
    @ObservationIgnored private var landing: Task<Void, Never>?

    /// Moving: the player's picture shows and the time follows it.
    var playing: Bool { live && !settling }

    /// Plays from `time`, or from the start once on the last frame.
    @discardableResult
    func play(_ playback: VideoPlayback, from time: Double) -> Bool {
        guard playback.asset != nil, !settling else { return false }
        let start = VideoFrames.playStart(time, duration: playback.duration, durationMs: playback.blob.durationMs, fps: playback.fps)
        // Already there: no seek. With no item yet, the item comes at the
        // player's last place, so it always goes where the owner stands.
        let at = playback.player.currentItem == nil ? nil : playback.player.currentTime().seconds
        if let at, at.isFinite, abs(at - start) <= 0.5 / max(playback.fps, 1) {} else { playback.seek(to: start, exact: true) }
        live = true
        playback.muted = soundOff
        playback.play()
        return true
    }

    func toggleSound(_ playback: VideoPlayback) {
        soundOff.toggle()
        playback.muted = soundOff
    }

    /// Where a paused player stands: the start of the frame showing.
    static func standing(_ playback: VideoPlayback) -> Double {
        // Until the item can take it, a seek only waits: the player's own clock still reads 0.
        let ready = playback.player.currentItem?.status == .readyToPlay
        let now = playback.pendingSeek?.seconds ?? (ready ? playback.player.currentTime().seconds : playback.time)
        return VideoFrames.paused(
            at: now.isFinite ? now : playback.time, duration: playback.duration, durationMs: playback.blob.durationMs, fps: playback.fps)
    }

    /// Pauses on the frame showing and hands its time to `land`, which reads
    /// that frame; done once it has. A second pause meanwhile waits for the first.
    func pause(_ playback: VideoPlayback, land: @escaping @MainActor (Double) async -> Void) async {
        if let landing { return await landing.value }
        guard live else { return }
        let task = Task { @MainActor in
            playback.pause()
            await land(Self.standing(playback))
        }
        landing = task
        settling = true
        await task.value
        if landing == task {
            landing = nil
            settling = false
            live = false
        }
    }

    /// Pauses at once where it stands, for what sets the time itself: a
    /// scrub, a jump, another video, or leaving. The time it stood at, if it played.
    @discardableResult
    func stop(_ playback: VideoPlayback?) -> Double? {
        guard live else { return nil }
        landing?.cancel()
        landing = nil
        settling = false
        live = false
        guard let playback else { return nil }
        playback.pause()
        return Self.standing(playback)
    }
}


/// handed back the same way: never stopped here, only paused when its page leaves.
@MainActor
@Observable
final class ViewerPlayers {
    private(set) var players: [String: VideoPlayback] = [:]
    @ObservationIgnored let adopted: VideoPlayback?

    init(adopted: VideoPlayback? = nil) {
        self.adopted = adopted
    }

    func keep(around id: String, in items: [MediaItem]) {
        let wanted = Set(MediaViewer.playerWindow(items, around: id))
        for (other, player) in players where !wanted.contains(other) {
            release(player)
            players[other] = nil
        }
        for item in items where wanted.contains(item.id) && players[item.id] == nil {
            if let adopted, adopted.blob.id == item.id {
                players[item.id] = adopted
            } else {
                players[item.id] = VideoPlayback(blob: item.blob)
            }
        }
        for (other, player) in players where other != id { player.pause() }
    }

    /// The viewer closing: its own players go; a handed-over one goes back as it is.
    func close() {
        for player in players.values where player !== adopted { player.stop() }
        players = [:]
    }

    private func release(_ player: VideoPlayback) {
        if player === adopted { player.pause() } else { player.stop() }
    }
}

/// Video frames made on the device: posters for tiles, filmstrips for
/// scrubbers, and exact frames for marks. Posters are kept on disk by blob,
/// whose ID names its content.
