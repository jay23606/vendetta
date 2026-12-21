import AVFoundation
import Foundation
import VendettaKit
import UIKit

// MARK: Posters and frames

/// The viewer's players: the page shown and its neighbours have one. A player
/// handed over by an inline tile is used as it is, same item and time, and
enum Posters {
    private static let memory: NSCache<NSString, UIImage> = {
        let cache = NSCache<NSString, UIImage>()
        cache.totalCostLimit = 48 * 1024 * 1024
        return cache
    }()
    /// Filmstrips by blob, read and written on the main thread only.
    @MainActor private static var strips: [String: [UIImage]] = [:]

    static var directory: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("posters", isDirectory: true)
    }

    private static func file(_ blob: String) -> URL {
        let safe = String(blob.unicodeScalars.filter { CharacterSet.alphanumerics.contains($0) || $0 == "-" }.map(Character.init))
        return directory.appendingPathComponent("\(safe).jpg")
    }

    static func cached(_ blob: String) -> UIImage? {
        if let hit = memory.object(forKey: blob as NSString) { return hit }
        guard let image = UIImage(contentsOfFile: file(blob).path) else { return nil }
        memory.setObject(image, forKey: blob as NSString, cost: cost(image))
        return image
    }

    private static func cost(_ image: UIImage) -> Int { Int(image.size.width * image.size.height * image.scale * image.scale) * 4 }

    @MainActor
    static func poster(_ blob: Blob, model: AppModel) async -> UIImage? {
        if let hit = cached(blob.id) { return hit }
        guard let url = await model.videoURL(blob) else { return nil }
        let asset = AVURLAsset(url: url)
        guard let image = await frame(asset, at: 0, maxPixels: 900, exact: false) else { return nil }
        memory.setObject(image, forKey: blob.id as NSString, cost: cost(image))
        if let data = image.jpegData(compressionQuality: 0.8) {
            try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            try? data.write(to: file(blob.id), options: .atomic)
        }
        return image
    }

    /// Every decode runs here, one at a time and never on the main thread:
    /// one decoder busy at a time keeps the device responsive.
    #if targetEnvironment(simulator)
        // The Linux simulator's decoder isn't safe beside a playing video on another thread.
        private static let decoder = DispatchQueue.main
    #else
        private static let decoder = DispatchQueue(label: "dev.gngeorgiev.vendetta.frames", qos: .userInitiated)
    #endif
    /// The generator is made, used, and let go on the decoder's queue only; a
    /// frame no one waits for any more (scrubbed past) is never decoded.
    private static let work = SerialWork(queue: decoder)

    /// The frame at `seconds`, at most `maxPixels` on its long side, oriented.
    static func frame(_ asset: AVAsset, at seconds: Double, maxPixels: CGFloat, exact: Bool) async -> UIImage? {
        nonisolated(unsafe) let asset = asset
        return await work.run { decode(asset, at: [seconds], maxPixels: maxPixels, exact: exact).first ?? nil }
    }

    /// The exact frame at `seconds`, else the nearest one just before it that
    /// can be read, with the time it is at.
    static func exactFrame(_ asset: AVAsset, at seconds: Double, fps: Double, maxPixels: CGFloat) async -> (image: UIImage, at: Double)? {
        for time in VideoFrames.attempts(seconds, fps: fps) {
            if Task.isCancelled { return nil }
            if let image = await frame(asset, at: time, maxPixels: maxPixels, exact: true) { return (image, time) }
        }
        return nil
    }

    /// Decodes on the decoder's queue; a frame that can't be read is nil.
    private static func decode(_ asset: AVAsset, at times: [Double], maxPixels: CGFloat, exact: Bool) -> [UIImage?] {
        let generator = generator(asset, maxPixels: maxPixels, exact: exact)
        return times.map { image(generator, at: $0) }
    }

    private static func generator(_ asset: AVAsset, maxPixels: CGFloat, exact: Bool) -> AVAssetImageGenerator {
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: maxPixels, height: maxPixels)
        if exact {
            generator.requestedTimeToleranceBefore = .zero
            generator.requestedTimeToleranceAfter = .zero
        }
        return generator
    }

    private static func image(_ generator: AVAssetImageGenerator, at seconds: Double) -> UIImage? {
        let time = VideoFrames.time(max(0, seconds))
        guard let image = try? generator.copyCGImage(at: time, actualTime: nil), image.width > 0, image.height > 0 else {
            return nil
        }
        // Decoded once more from JPEG: a plain bitmap whatever the decoder handed back.
        return UIImage(cgImage: image).jpegData(compressionQuality: 0.92).flatMap(UIImage.init(data:))
    }

    struct ExactFrame: @unchecked Sendable {
        let image: UIImage
        /// Where it was read: the time asked, or a frame or a few before it.
        let at: Double
    }

    /// Exact frames at several times in one pass over one asset, each found
    /// as the editor finds it: the time asked, else up to three frames before.
    /// Without `fps`, the frames before step back a thirtieth of a second.
    static func exactFrames(_ asset: AVAsset, at times: [Double], fps: Double? = nil, maxPixels: CGFloat) async -> [ExactFrame?] {
        nonisolated(unsafe) let asset = asset
        return await work.run {
            let rate = fps ?? 30
            let tries = times.map { VideoFrames.attempts($0, fps: rate) }
            let generator = generator(asset, maxPixels: maxPixels, exact: true)
            return tries.map { attempts -> ExactFrame? in
                for time in attempts {
                    if let image = image(generator, at: time) { return ExactFrame(image: image, at: time) }
                }
                return nil
            }
        } ?? Array(repeating: nil, count: times.count)
    }

    /// An audio file's loudness in `buckets` peaks of 0...1, read from its
    /// kept copy on the decoder's queue; nil when it can't be read.
    static func waveform(_ url: URL, durationMs: Int, buckets: Int) async -> [Float]? {
        await waves.run { () -> [Float]? in
            let asset = AVURLAsset(url: url)
            guard let track = asset.tracks(withMediaType: .audio).first, let reader = try? AVAssetReader(asset: asset) else { return nil }
            let output = AVAssetReaderTrackOutput(
                track: track,
                outputSettings: [
                    AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
                    AVLinearPCMIsBigEndianKey: false, AVNumberOfChannelsKey: 1,
                ])
            guard reader.canAdd(output) else { return nil }
            reader.add(output)
            guard reader.startReading() else { return nil }
            // Each sample folds into the bucket of its place in the sound as it is read:
            // nothing is kept but the peaks, and a long file lines up with its play head.
            var folder: PeakFolder?
            while let buffer = output.copyNextSampleBuffer(), let block = CMSampleBufferGetDataBuffer(buffer) {
                if folder == nil {
                    let rate = CMSampleBufferGetFormatDescription(buffer)
                        .flatMap { CMAudioFormatDescriptionGetStreamBasicDescription($0)?.pointee.mSampleRate } ?? 44_100
                    folder = PeakFolder(total: Int(Double(durationMs) / 1000 * rate), buckets: buckets)
                }
                let length = CMBlockBufferGetDataLength(block)
                var chunk = [Int16](repeating: 0, count: length / 2)
                chunk.withUnsafeMutableBytes { _ = CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: length, destination: $0.baseAddress!) }
                folder?.add(chunk)
            }
            return folder?.peaks
        } ?? nil
    }

    /// Waveforms read apart from frames, so posters and frames never wait behind a long sound.
    #if targetEnvironment(simulator)
        private static let waves = SerialWork(queue: DispatchQueue.main)
    #else
        private static let waves = SerialWork(queue: DispatchQueue(label: "dev.gngeorgiev.vendetta.waveforms", qos: .utility))
    #endif

    /// `count` frames spread over the video, for a scrubber.
    @MainActor
    static func strip(_ blob: String, asset: AVAsset, duration: Double, count: Int) async -> [UIImage] {
        if let hit = strips[blob], hit.count == count { return hit }
        guard duration > 0 else { return [] }
        nonisolated(unsafe) let asset = asset
        let times = (0..<count).map { duration * (Double($0) + 0.5) / Double(count) }
        let images: [UIImage] = await work.run { decode(asset, at: times, maxPixels: 160, exact: false).compactMap { $0 } } ?? []
        if images.count == count { strips[blob] = images }
        return images
    }

    @MainActor
    static func clear() {
        memory.removeAllObjects()
        strips = [:]
        try? FileManager.default.removeItem(at: directory)
    }
}

// MARK: Drawing marks

/// How marks look, wherever they are drawn: on the editor, on a sent reply,
/// and on the pictures sent to the agent. Highlights and numbers, never notes.
enum MarkDrawing {
    static let ink = UIColor.systemYellow
    static let selectedInk = UIColor.white

    /// Draws `marks` over `rect`, the picture's place in the context.
    static func draw(_ marks: [Mark], in rect: CGRect, context: CGContext, selected: String? = nil, scale: CGFloat = 1) {
        // A view not laid out yet has no room: nothing to draw, and no NaN to draw with.
        guard !marks.isEmpty, rect.width > 1, rect.height > 1, rect.width.isFinite, rect.height.isFinite,
            rect.minX.isFinite, rect.minY.isFinite
        else { return }
        let unit = max(rect.width, rect.height) / 400 * scale
        // A frame or segment mark with no place on the picture shows its number in the corner.
        var corner = CGPoint(x: rect.minX + max(14, 12 * unit), y: rect.minY + max(14, 12 * unit))
        for mark in marks where mark.region == nil {
            badge(mark.number, at: corner, unit: unit, color: mark.id == selected ? selectedInk : ink, context: context)
            corner.x += max(22, 18 * unit)
        }
        for mark in marks {
            guard let region = mark.region else { continue }
            let color = mark.id == selected ? selectedInk : ink
            switch region {
            case .rect(let box):
                let frame = CGRect(
                    x: rect.minX + box.x * rect.width, y: rect.minY + box.y * rect.height,
                    width: box.w * rect.width, height: box.h * rect.height)
                let path = UIBezierPath(roundedRect: frame, cornerRadius: 3 * unit)
                // A dark edge under the ink keeps it legible on any picture.
                let width = max(2, 2.5 * unit)
                UIColor.black.withAlphaComponent(0.45).setStroke()
                path.lineWidth = width + max(2, 2 * unit)
                path.stroke()
                color.setStroke()
                path.lineWidth = width
                path.stroke()
                badge(mark.number, at: CGPoint(x: frame.minX, y: frame.minY), unit: unit, color: color, context: context)
            case .stroke(let stroke):
                guard let first = stroke.points.first else { continue }
                let path = UIBezierPath()
                func point(_ p: MarkPoint) -> CGPoint { CGPoint(x: rect.minX + p.x * rect.width, y: rect.minY + p.y * rect.height) }
                path.move(to: point(first))
                for p in stroke.points.dropFirst() { path.addLine(to: point(p)) }
                path.lineWidth = max(3, stroke.width * rect.width)
                path.lineCapStyle = .round
                path.lineJoinStyle = .round
                context.saveGState()
                color.withAlphaComponent(0.45).setStroke()
                path.stroke()
                context.restoreGState()
                badge(mark.number, at: point(first), unit: unit, color: color, context: context)
            }
        }
    }

    static func badge(_ number: Int, at point: CGPoint, unit: CGFloat, color: UIColor, context: CGContext) {
        let size = max(18, 15 * unit)
        let circle = CGRect(x: point.x - size / 2, y: point.y - size / 2, width: size, height: size)
        UIColor.black.withAlphaComponent(0.45).setFill()
        UIBezierPath(ovalIn: circle.insetBy(dx: -max(1, unit), dy: -max(1, unit))).fill()
        color.setFill()
        UIBezierPath(ovalIn: circle).fill()
        let text = "\(number)" as NSString
        let font = UIFont.systemFont(ofSize: size * 0.62, weight: .bold)
        let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: UIColor.black]
        let measured = text.size(withAttributes: attributes)
        text.draw(at: CGPoint(x: circle.midX - measured.width / 2, y: circle.midY - measured.height / 2), withAttributes: attributes)
    }

    /// The picture with its marks, at most `maxPixels` on its long side.
    static func render(_ image: UIImage, marks: [Mark], maxPixels: CGFloat = 2048) -> UIImage {
        let size = image.size
        let factor = min(1, maxPixels / max(size.width * image.scale, size.height * image.scale, 1))
        let target = CGSize(width: (size.width * image.scale * factor).rounded(), height: (size.height * image.scale * factor).rounded())
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        return UIGraphicsImageRenderer(size: target, format: format).image { context in
            image.draw(in: CGRect(origin: .zero, size: target))
            draw(marks, in: CGRect(origin: .zero, size: target), context: context.cgContext)
        }
    }

    /// As sent: a JPEG within the photo bounds.
    static func attachment(_ image: UIImage, marks: [Mark]) throws -> OutgoingAttachment {
        var picture = render(image, marks: marks)
        for quality in [0.85, 0.7, 0.55] as [CGFloat] {
            if let data = picture.jpegData(compressionQuality: quality), data.count <= 1_500_000 {
                return OutgoingAttachment(kind: .photo, mime: "image/jpeg", data: data, fileName: nil, duration: nil)
            }
        }
        picture = render(image, marks: marks, maxPixels: 1400)
        guard let data = picture.jpegData(compressionQuality: 0.7) else { throw MediaError.unreadable }
        return OutgoingAttachment(kind: .photo, mime: "image/jpeg", data: data, fileName: nil, duration: nil)
    }
}

/// A view that draws itself, hidden until it has room: nothing is drawn at zero size.
class DrawingView: UIView {
    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        isUserInteractionEnabled = false
        isHidden = frame.width < 1 || frame.height < 1
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        let empty = bounds.width < 1 || bounds.height < 1 || !bounds.width.isFinite || !bounds.height.isFinite
        if isHidden != empty { isHidden = empty }
    }
}

/// Peaks of a sound, and the strip images drawn from them.
/// Peaks gathered as a sound is read: each sample counts toward the bucket
/// of its place in the whole, `total` samples long.
struct PeakFolder {
    let total: Int
    let buckets: Int
    private var loudest: [Int]
    private var seen = 0

    init(total: Int, buckets: Int) {
        self.total = max(total, 1)
        self.buckets = max(buckets, 1)
        loudest = Array(repeating: 0, count: max(buckets, 1))
    }

    mutating func add(_ samples: [Int16]) {
        for sample in samples {
            let bucket = min(buckets - 1, seen * buckets / total)
            loudest[bucket] = max(loudest[bucket], abs(Int(sample)))
            seen += 1
        }
    }

    /// 0...1, scaled to the loudest.
    var peaks: [Float]? {
        guard seen > 0 else { return nil }
        let top = Float(loudest.max() ?? 0)
        return loudest.map { top > 0 ? Float($0) / top : 0 }
    }
}

enum SoundPeaks {
    /// Waveforms read this session, by blob: a blob names its content.
    @MainActor static var kept: [String: [Float]] = [:]

    /// A kept audio file's waveform, read once per blob.
    @MainActor
    static func waveform(_ blob: Blob, model: AppModel, buckets: Int = 240) async -> [Float]? {
        if let hit = kept[blob.id] { return hit }
        guard let file = model.videoCache.file(blob),
            let peaks = await Posters.waveform(file, durationMs: blob.durationMs ?? 0, buckets: buckets)
        else { return nil }
        reads += 1
        kept[blob.id] = peaks
        return peaks
    }

    /// Waveforms read from files: tests read it.
    @MainActor static var reads = 0

    /// The waveform drawn across `count` images, as the scrubber lays out frames.
    @MainActor
    static func slices(_ peaks: [Float], count: Int) -> [UIImage] {
        let size = CGSize(width: 40, height: 40)
        let per = max(1, peaks.count / count)
        return (0..<count).map { slice in
            let part = Array(peaks.dropFirst(slice * per).prefix(per))
            return UIGraphicsImageRenderer(size: size).image { context in
                UIColor(white: 0.12, alpha: 1).setFill()
                context.fill(CGRect(origin: .zero, size: size))
                UIColor(white: 1, alpha: 0.8).setFill()
                let step = size.width / CGFloat(max(part.count, 1))
                for (index, peak) in part.enumerated() {
                    let height = max(1, CGFloat(peak) * size.height * 0.9)
                    context.fill(CGRect(x: CGFloat(index) * step, y: (size.height - height) / 2, width: max(0.5, step - 0.5), height: height))
                }
            }
        }
    }
}

extension VideoFrames {
    /// Seconds as a media time, to the microsecond: frame times off a 1/600
    /// grid (29.97 fps) would otherwise round to just before their frame,
    /// which an exact read then answers with the frame before.
    static func time(_ seconds: Double) -> CMTime { CMTime(seconds: seconds, preferredTimescale: 1_000_000) }
}
