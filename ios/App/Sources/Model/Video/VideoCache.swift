import Foundation
import VendettaKit
import Observation

// MARK: Subtitles

/// A video's timed text tracks: each loaded once through `media` (kept on
/// disk by its ID, which names its content) and parsed, and which track the
/// owner turned on for each video, kept on this device. Off unless chosen:
/// these videos burn their captions in.
@MainActor
@Observable
final class SubtitleStore {
    private(set) var cues: [String: [Cue]] = [:]
    /// What each loaded track shows over its video, by track.
    private(set) var captions: [String: [CaptionSpan]] = [:]
    private(set) var choices: [String: String]
    @ObservationIgnored private var loading: [String: Task<[Cue]?, Never>] = [:]
    @ObservationIgnored let directory: URL
    @ObservationIgnored private let defaults: UserDefaults
    static let choicesKey = "captionChoices"

    init(
        directory: URL = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("subtitles", isDirectory: true),
        defaults: UserDefaults = .standard
    ) {
        self.directory = directory
        self.defaults = defaults
        choices = defaults.dictionary(forKey: Self.choicesKey) as? [String: String] ?? [:]
    }

    /// The track shown over `video`, if the owner turned one on and it is still kept.
    func chosen(_ video: Blob) -> Subtitle? {
        guard let id = choices[video.id] else { return nil }
        return video.tracks.first { $0.id == id }
    }

    /// Turns a track on for a video, or off with nil; kept on this device.
    func choose(_ track: Subtitle?, for video: Blob) {
        choices[video.id] = track?.id
        defaults.set(choices, forKey: Self.choicesKey)
    }

    /// The track's cues, loaded once.
    func load(_ track: Subtitle, model: AppModel) async -> [Cue]? {
        if let hit = cues[track.id] { return hit }
        if let task = loading[track.id] { return await task.value }
        let file = directory.appendingPathComponent("\(track.id).vtt")
        // Read and parsed off the main thread: a track may be a megabyte.
        let parse = { (data: Data?) async -> [Cue]? in
            guard let data else { return nil }
            return await Task.detached(priority: .userInitiated) { String(data: data, encoding: .utf8).flatMap(WebVTT.parse) }.value
        }
        let task = Task { () -> [Cue]? in
            let kept = await Task.detached(priority: .userInitiated) { try? Data(contentsOf: file) }.value
            if let parsed = await parse(kept) { return parsed }
            for fresh in [false, true] {
                guard let url = await model.media(track.id, fresh: fresh).url else { return nil }
                let data: Data? =
                    url.isFileURL
                    ? await Task.detached { try? Data(contentsOf: url) }.value : try? await URLSession.shared.data(from: url).0
                guard let data, let parsed = await parse(data) else {
                    model.dropGrant(track.id)
                    continue
                }
                try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                try? data.write(to: file, options: .atomic)
                return parsed
            }
            return nil
        }
        loading[track.id] = task
        let result = await task.value
        loading[track.id] = nil
        if let result {
            captions[track.id] = WebVTT.captions(result)
            cues[track.id] = result
        }
        return result
    }

    func clear() {
        cues = [:]
        captions = [:]
        choices = [:]
        defaults.removeObject(forKey: Self.choicesKey)
        try? FileManager.default.removeItem(at: directory)
    }
}

// MARK: Kept videos

/// Whole copies of the videos the owner played, one per blob under Caches,
/// named by blob: a blob names its content, so a copy is never stale. A
/// download begins when a video plays, never just because it was shown,
/// goes to a part file beside the copy, and is kept only once whole. A cut
/// download goes on by range from what it has, with a new URL after a
/// failure; one that keeps failing stops, and the next play goes on from
/// its part. It waits while the video's own stream is short of data. At
/// most `VideoKeeping.cap` is kept, the least recently used going first;
/// iOS may also purge Caches.
@MainActor
final class VideoCache {
    /// Adds the bytes `url` serves to `part`, from its length on (from the
    /// start when the server sends the whole file), until the answer ends.
    typealias Fetch = @Sendable (_ url: URL, _ part: URL) async throws -> Void
    /// A new URL for a blob after a failed try.
    typealias Refresh = @MainActor () async -> URL?

    let directory: URL
    let cap: Int64
    private let fetch: Fetch
    private var downloads: [String: Task<URL?, Never>] = [:]
    /// Which download of a blob is current, so a finished one forgets only itself.
    private var downloadTokens: [String: UUID] = [:]
    /// Downloads begun, by blob: tests read it.
    private(set) var fetches: [String: Int] = [:]
    /// Copies open in a player, by blob, with how many: never evicted.
    private var playing: [String: Int] = [:]
    /// Blobs whose stream is short of data: their downloads wait.
    private var held: Set<String> = []
    /// The try under way for each download, cancelled when it is held.
    private var tries: [String: Task<Void, Error>] = [:]
    /// Seconds between checks while held, and the backoff's unit: tests shorten them.
    var pause: Double = 0.5
    var backoffUnit: Double = 1

    func opened(_ id: String) { playing[id, default: 0] += 1 }

    func closed(_ id: String) {
        playing[id] = (playing[id] ?? 1) > 1 ? playing[id]! - 1 : nil
    }

    /// Holds a blob's download while its stream waits for data, so the
    /// player gets the link; lets it go on once the player plays again.
    func hold(_ id: String, _ on: Bool) {
        if on {
            if held.insert(id).inserted { tries[id]?.cancel() }
        } else {
            held.remove(id)
        }
    }

    func isHeld(_ id: String) -> Bool { held.contains(id) }

    nonisolated static var standard: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("videos", isDirectory: true)
    }

    init(directory: URL = VideoCache.standard, cap: Int64 = VideoKeeping.cap, fetch: @escaping Fetch = VideoCache.download) {
        self.directory = directory
        self.cap = cap
        self.fetch = fetch
    }

    nonisolated static func download(_ url: URL, into part: URL) async throws {
        if !FileManager.default.fileExists(atPath: part.path) {
            FileManager.default.createFile(atPath: part.path, contents: nil)
        }
        let handle = try FileHandle(forWritingTo: part)
        defer { try? handle.close() }
        if url.isFileURL {
            try handle.truncate(atOffset: 0)
            try handle.write(contentsOf: Data(contentsOf: url))
            return
        }
        let offset = try handle.seekToEnd()
        var request = URLRequest(url: url)
        request.setValue("bytes=\(offset)-", forHTTPHeaderField: "Range")
        request.cachePolicy = .reloadIgnoringLocalCacheData
        let receiver = PartReceiver(handle: handle, offset: Int64(offset))
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 60
        let session = URLSession(configuration: configuration, delegate: receiver, delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let task = session.dataTask(with: request)
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                receiver.onFinish { continuation.resume(with: $0) }
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
    }

    private func folder(_ id: String) -> URL { directory.appendingPathComponent(id, isDirectory: true) }

    /// Its copy's place, named as the video was, for Share and Save to Photos.
    func target(_ blob: Blob) -> URL {
        let ext = Self.fileExtension(blob)
        let base = (blob.fileName.map { ($0 as NSString).deletingPathExtension } ?? blob.id).replacingOccurrences(of: "/", with: "-")
        return folder(blob.id).appendingPathComponent("\(base.isEmpty ? blob.id : base).\(ext)")
    }

    /// Named so AVFoundation knows the format.
    static func fileExtension(_ blob: Blob) -> String {
        switch blob.mime {
        case "video/quicktime": "mov"
        case "audio/mp4", "audio/m4a", "audio/x-m4a": "m4a"
        case "audio/mpeg", "audio/mp3": "mp3"
        case "audio/wav", "audio/x-wav", "audio/wave": "wav"
        case "audio/flac", "audio/x-flac": "flac"
        default: blob.mime.hasPrefix("audio/") ? ((blob.fileName as NSString?)?.pathExtension.lowercased() ?? "m4a") : "mp4"
        }
    }

    /// The whole copy, if this device has it; marked as just used.
    func file(_ blob: Blob) -> URL? {
        let url = target(blob)
        guard let size = (try? FileManager.default.attributesOfItem(atPath: url.path))?[.size] as? NSNumber,
            VideoKeeping.whole(bytes: size.int64Value, size: blob.size)
        else { return nil }
        try? FileManager.default.setAttributes([.modificationDate: Date()], ofItemAtPath: url.path)
        return url
    }

    /// The download under way for a blob, if any.
    func downloading(_ id: String) -> Task<URL?, Never>? { downloads[id] }

    /// Its part file, where a download grows until it is whole.
    func part(_ blob: Blob) -> URL {
        let target = target(blob)
        return target.deletingLastPathComponent().appendingPathComponent(".\(target.lastPathComponent).part")
    }

    private static func length(_ url: URL) -> Int64? {
        ((try? FileManager.default.attributesOfItem(atPath: url.path))?[.size] as? NSNumber)?.int64Value
    }

    /// Downloads the whole video once, in the background, from the URL it
    /// streams from, asking `refresh` for a new one after a failed try; one
    /// download per blob. The copy, once kept.
    @discardableResult
    func keep(_ blob: Blob, from url: URL, refresh: Refresh? = nil) -> Task<URL?, Never> {
        if let download = downloads[blob.id] { return download }
        if let file = file(blob) { return Task { file } }
        fetches[blob.id, default: 0] += 1
        let target = target(blob)
        let part = part(blob)
        let generation = generation
        let work: @MainActor () async -> URL? = { [weak self] in
            guard let self else { return nil }
            var url = url
            var failures = 0
            try? FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
            while true {
                // Cleared while it downloaded (a reset): nothing is kept.
                guard generation == self.generation, !Task.isCancelled else { return nil }
                let had = Self.length(part) ?? 0
                if VideoKeeping.whole(bytes: had, size: blob.size) { break }
                // Longer than the blob: not its bytes.
                if had > Int64(blob.size) { try? FileManager.default.removeItem(at: part) }
                if self.held.contains(blob.id) {
                    try? await Task.sleep(nanoseconds: UInt64(self.pause * 1e9))
                    continue
                }
                let fetch = self.fetch
                let attempt = Task.detached { try await fetch(url, part) }
                self.tries[blob.id] = attempt
                let result = await attempt.result
                self.tries[blob.id] = nil
                let grew = (Self.length(part) ?? 0) > had
                if case .success = result, VideoKeeping.whole(bytes: Self.length(part) ?? 0, size: blob.size) { break }
                // Held for the player: no failure, it goes on once let go.
                if self.held.contains(blob.id) { continue }
                failures = grew ? 1 : failures + 1
                guard failures < VideoKeeping.tries else { return nil }
                try? await Task.sleep(nanoseconds: UInt64(VideoKeeping.backoff(failures) * self.backoffUnit * 1e9))
                guard generation == self.generation else { return nil }
                if let fresh = await refresh?() { url = fresh }
            }
            guard generation == self.generation else { return nil }
            do {
                try? FileManager.default.removeItem(at: target)
                try FileManager.default.moveItem(at: part, to: target)
            } catch {
                try? FileManager.default.removeItem(at: part)
                return nil
            }
            self.trim(keeping: blob.id)
            return target
        }
        // Forgotten before anyone awaiting it hears how it ended, so a keep right after a failed
        // one starts afresh; the token spares a newer download of the same blob.
        let token = UUID()
        let task = Task { [weak self] () -> URL? in
            let kept = await work()
            if self?.downloadTokens[blob.id] == token {
                self?.downloads[blob.id] = nil
                self?.downloadTokens[blob.id] = nil
            }
            return kept
        }
        downloads[blob.id] = task
        downloadTokens[blob.id] = token
        return task
    }

    /// Takes a file this device already has whole as a blob's copy, as the
    /// owner's own upload once Vendetta named it: moved, never downloaded.
    @discardableResult
    func adopt(_ blob: Blob, moving file: URL) -> URL? {
        let size = (try? FileManager.default.attributesOfItem(atPath: file.path))?[.size] as? NSNumber
        guard let size, VideoKeeping.whole(bytes: size.int64Value, size: blob.size) else { return nil }
        let target = target(blob)
        do {
            try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? FileManager.default.removeItem(at: target)
            try FileManager.default.moveItem(at: file, to: target)
        } catch {
            return nil
        }
        trim(keeping: blob.id)
        return target
    }

    /// A copy that won't play goes, so the next player streams.
    func drop(_ id: String) { try? FileManager.default.removeItem(at: folder(id)) }

    /// Drops the least recently used copies over the cap.
    func trim(keeping id: String) {
        let manager = FileManager.default
        guard let folders = try? manager.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil) else { return }
        var copies: [VideoKeeping.Copy] = []
        for folder in folders {
            let files = (try? manager.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
            var bytes: Int64 = 0
            var used = Date.distantPast
            for file in files {
                guard let attributes = try? manager.attributesOfItem(atPath: file.path) else { continue }
                bytes += (attributes[.size] as? NSNumber)?.int64Value ?? 0
                used = max(used, attributes[.modificationDate] as? Date ?? .distantPast)
            }
            copies.append(VideoKeeping.Copy(id: folder.lastPathComponent, bytes: bytes, used: used))
        }
        for id in VideoKeeping.evictions(copies, cap: cap, keep: Set(downloads.keys).union(playing.keys).union([id])) { drop(id) }
    }

    /// Lets go of every copy; a download still running keeps nothing.
    func clear() {
        generation += 1
        try? FileManager.default.removeItem(at: directory)
    }

    /// One more each clear: a download begun before it keeps nothing after.
    private var generation = 0
}

/// Writes a download's answer into its part file as it arrives, so a cut
/// leaves every byte that came.
private final class PartReceiver: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let handle: FileHandle
    private let offset: Int64
    private let lock = NSLock()
    private var failure: Error?
    private var finish: ((Result<Void, Error>) -> Void)?

    init(handle: FileHandle, offset: Int64) {
        self.handle = handle
        self.offset = offset
    }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        let http = response as? HTTPURLResponse
        switch VideoKeeping.answer(status: http?.statusCode ?? 0, contentRange: http?.value(forHTTPHeaderField: "Content-Range"), offset: offset) {
        case .append:
            completionHandler(.allow)
        case .restart:
            do {
                try handle.truncate(atOffset: 0)
                completionHandler(.allow)
            } catch {
                fail(error)
                completionHandler(.cancel)
            }
        case .refused:
            fail(URLError(.badServerResponse))
            completionHandler(.cancel)
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        do {
            try handle.write(contentsOf: data)
        } catch {
            fail(error)
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let finish = lock.withLock { () -> ((Result<Void, Error>) -> Void)? in
            defer { self.finish = nil }
            return self.finish
        }
        if let failure = lock.withLock({ self.failure }) ?? error {
            finish?(.failure(failure))
        } else {
            finish?(.success(()))
        }
    }

    func onFinish(_ finish: @escaping (Result<Void, Error>) -> Void) {
        lock.withLock { self.finish = finish }
    }

    private func fail(_ error: Error) {
        lock.withLock { if failure == nil { failure = error } }
    }
}

