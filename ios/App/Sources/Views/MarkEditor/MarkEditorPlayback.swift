import AVFoundation
import SwiftUI
import UIKit
import VendettaKit

extension MarkEditor {
    // MARK: Actions

    func save() { model.setMarkDraft(draft, for: message) }

    func create(_ region: MarkRegion) {
        var mark: Mark
        if isVideo {
            // A region on a frame its selected frame or segment mark has none for joins it.
            if let id = selected, var existing = draft.mark(id), existing.blob == current, existing.region == nil,
                let time = existing.time, abs(time.frameMs - timeMs) <= frameSlop
            {
                existing.region = region
                draft.update(existing)
                save()
                Haptics.select()
                return
            }
            mark = Mark(blob: current, time: .at(timeMs), region: region)
        } else {
            mark = Mark(blob: current, region: region)
        }
        mark = draft.add(mark)
        selected = mark.id
        save()
        Haptics.select()
        writing = true
    }

    func addFrameMark() {
        guard draft.marks.count < MarkDraft.maxMarks else { return problemToast("At most \(MarkDraft.maxMarks) marks.") }
        let mark = draft.add(Mark(blob: current, time: .at(timeMs)))
        selected = mark.id
        save()
        Haptics.select()
        writing = true
    }

    func addSegment(from start: Double) {
        let (a, b) = (Int((min(start, time) * 1000).rounded()), Int((max(start, time) * 1000).rounded()))
        pendingIn = nil
        guard b > a else { return problemToast("Move to another time to end the segment.") }
        let mark = draft.add(Mark(blob: current, time: .segment(start: a, end: b)))
        selected = mark.id
        save()
        Haptics.select()
        writing = true
    }

    func setSegment(_ id: String, start: Int, end: Int) {
        guard var mark = draft.mark(id) else { return }
        guard end > start else { return problemToast("A segment must end after it starts.") }
        mark.time = .segment(start: start, end: end)
        draft.update(mark)
        save()
    }

    func remove(_ id: String) {
        draft.remove(id)
        if selected == id { selected = nil }
        save()
    }

    private func problemToast(_ text: String) {
        model.toast = AppModel.Toast(text: text, isError: true)
        Haptics.error()
    }

    func jump(to mark: Mark) {
        selected = mark.id
        if mark.blob != current { current = mark.blob }
        if let time = mark.time {
            times[mark.blob] = clamped(Double(time.frameMs) / 1000)
            if mark.blob == current { showFrame(exact: true) }
        }
    }

    func step(_ frames: Int) {
        guard let playback else { return }
        // Land halfway through the next frame, so frames stay apart and each reads as itself,
        // and never past the last readable one; a sound steps by tenths.
        let rate = isAudio ? 10 : playback.fps
        let next = VideoFrames.middle(of: VideoFrames.index(at: time, fps: rate) + frames, fps: rate)
        times[current] = clamped(next)
        showFrame(exact: true)
    }

    // MARK: Playing

    /// Plays from where the owner stands; from the start once on the last frame.
    func play() {
        guard let playback else { return }
        if player.play(playback, from: time) {
            writing = false
            frameTask?.cancel()
        }
    }

    /// Pauses on the frame shown and reads it exactly, the picture marks go on.
    func pause() { Task { await settle() } }

    private func settle() async {
        guard let playback else { return }
        let blob = current
        let audio = isAudio
        await player.pause(playback) { at in
            times[blob] = at
            guard !audio else { return }
            showFrame(exact: true)
            await frameTask?.value
        }
    }

    /// Pauses at once where it stands, for what moves the time itself.
    func stopLive(_ id: String? = nil) {
        let id = id ?? current
        if let at = player.stop(videos[id]) { times[id] = at }
    }

    /// What places or edits a mark at the time shown: while playing, it pauses
    /// first and waits for the exact frame, so the mark lands on the picture seen.
    func onFrame(_ action: @escaping () -> Void) {
        guard player.live else { return action() }
        let id = current
        Task {
            await settle()
            guard current == id else { return }
            action()
        }
    }

    // MARK: Pictures

    func load(_ id: String) async {
        guard let item = items.first(where: { $0.id == id }) else { return }
        if item.blob.isVideo || item.blob.isAudioFile {
            // Only the video or sound shown keeps a player.
            for (other, player) in videos where other != id {
                player.stop()
                videos[other] = nil
            }
            // Silent while only its frames are read; Play turns the sound on, as in the chat.
            let playback = videos[id] ?? VideoPlayback(blob: item.blob, muted: true)
            videos[id] = playback
            // Its frames need only the asset; the player gets its item on Play.
            await playback.start(model: model, at: times[id] ?? 0, item: false)
            if id == current { times[id] = clamped(times[id] ?? 0) }
            if item.blob.isAudioFile {
                // Its waveform from the kept copy; a plain timeline until there is one.
                if waves[id] == nil, let peaks = await SoundPeaks.waveform(item.blob, model: model) {
                    waves[id] = peaks
                    strips[id] = SoundPeaks.slices(peaks, count: 12)
                }
                return
            }
            showFrame(exact: true)
            if strips[id] == nil, let asset = playback.asset {
                strips[id] = await Posters.strip(id, asset: asset, duration: playback.duration, count: 12)
            }
        } else if pictures[id] == nil {
            guard let url = await model.blobURL(id) else { return }
            let path = url.path
            let image = await Task.detached(priority: .userInitiated) { UIImage(contentsOfFile: path)?.preparingForDisplay() }.value
            pictures[id] = image
        }
    }

    func showFrame(exact: Bool) {
        guard isVideo, let playback, let asset = playback.asset else { return }
        let key = self.key
        let blob = current
        let seconds = time
        frameTask?.cancel()
        // An exact frame already read is shown as it is.
        if exact, pictures[key] != nil { return }
        frameTask = Task {
            if !exact {
                guard let image = await Posters.frame(asset, at: seconds, maxPixels: 640, exact: false), !Task.isCancelled else { return }
                preview = (blob, image)
                return
            }
            guard let (image, at) = await Posters.exactFrame(asset, at: seconds, fps: playback.fps, maxPixels: 2048) else {
                if !Task.isCancelled { frameProblem = "This frame can't be read. Step back a frame." }
                return
            }
            guard !Task.isCancelled else { return }
            frameProblem = nil
            // A frame read just before the one asked is where the editor stands.
            if at != seconds, times[blob] == seconds { times[blob] = at }
            let shownKey = "\(blob)@\(Int((at * 1000).rounded()))"
            // Few frames stay in memory: the one shown and those marked.
            let keep = Set(draft.marks.compactMap { mark in mark.time.map { "\(mark.blob)@\($0.frameMs)" } })
            pictures = pictures.filter { !$0.key.contains("@") || keep.contains($0.key) || $0.key == key || $0.key == shownKey }
            pictures[shownKey] = image
        }
    }

    // MARK: Sending

    func send() async {
        let cues = CueMarks.table(items.map(\.blob), loaded: model.subtitles.cues)
        if let problem = draft.problem(media: items.map(\.blob), cues: cues) ?? draft.voiceProblem(maxSeconds: model.voiceLimit) {
            self.problem = problem
            Haptics.error()
            return
        }
        sending = true
        defer { sending = false }
        var attachments: [(attachment: OutgoingAttachment, numbers: [Int])] = []
        for picture in draft.pictures {
            guard let base = await baseImage(picture) else {
                let numbers = picture.numbers.map(String.init).joined(separator: ", ")
                problem = "The picture for mark \(numbers) can't be read. Try again, or move that mark to another frame."
                return
            }
            let marks = draft.marks.filter { picture.numbers.contains($0.number) }
            do {
                attachments.append((try MarkDrawing.attachment(base, marks: marks), picture.numbers))
            } catch {
                problem = "A marked picture couldn't be made."
                return
            }
        }
        var marked: [Blob] = []
        for mark in draft.marks where !marked.contains(where: { $0.id == mark.blob }) {
            if let blob = items.first(where: { $0.id == mark.blob })?.blob { marked.append(blob) }
        }
        // The draft and its recordings stay until the agent accepts the send.
        save()
        let send = MarkSend(
            draft: message, topic: draft.topic, replyTo: replyTo, text: draft.text, marks: draft.marks, marked: marked,
            replyVoice: draft.replyVoice)
        guard model.postMarks(send, pictures: attachments) else {
            problem = "A recording is no longer on this iPhone. Record it again."
            return
        }
        composing = false
        dismiss()
    }

    private func baseImage(_ picture: MarkPicture) async -> UIImage? {
        guard let blob = items.first(where: { $0.id == picture.blob })?.blob else { return nil }
        if blob.isVideo {
            // A video not shown gets a player just for its frame.
            let playback = videos[blob.id] ?? VideoPlayback(blob: blob, muted: true)
            await playback.start(model: model, item: false)
            defer { if videos[blob.id] !== playback { playback.stop() } }
            guard let asset = playback.asset else { return nil }
            return await Posters.exactFrame(asset, at: Double(picture.timeMs ?? 0) / 1000, fps: playback.fps, maxPixels: 2048)?.image
        }
        if let image = pictures[blob.id] { return image }
        guard let url = await model.blobURL(blob.id) else { return nil }
        return UIImage(contentsOfFile: url.path)
    }
}
