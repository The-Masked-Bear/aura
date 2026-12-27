import Foundation
import AVFoundation
import CoreMedia
import AudioToolbox
import MediaExtension
import ExtensionFoundation

final class AuraFormatReaderAppExtension: NSObject, MEFormatReaderExtension {
    required override init() {
        super.init()
    }

    func formatReader(
        with primaryByteSource: MEByteSource,
        options: MEFormatReaderInstantiationOptions?
    ) throws -> any MEFormatReader {
        return try AuraFormatReader(byteSource: primaryByteSource)
    }
}

final class AuraFormatReader: NSObject, MEFormatReader {
    private let byteSource: MEByteSource
    private let handleLock = NSLock()
    private var handle: OpaquePointer?
    private var streamInfo = AuraCInfo()
    private let sampleRate: Double

    init(byteSource: MEByteSource) throws {
        self.byteSource = byteSource
        let fileLen = Int(byteSource.fileLength)
        guard fileLen > 8 && fileLen <= 512 * 1024 * 1024 else {
            throw MEError(.parsingFailure)
        }
        var data = Data()
        data.reserveCapacity(fileLen)
        var total = 0
        while total < fileLen {
            let want = min(65536, fileLen - total)
            let sem = DispatchSemaphore(value: 0)
            var chunkData: Data?
            var readErr: (any Error)?
            byteSource.read(length: want, from: Int64(total)) { chunk, err in
                chunkData = chunk
                readErr = err
                sem.signal()
            }
            sem.wait()
            if let err = readErr {
                throw err
            }
            guard let chunk = chunkData, !chunk.isEmpty else {
                break
            }
            data.append(chunk)
            total += chunk.count
        }
        guard total == fileLen else {
            throw MEError(.parsingFailure)
        }

        var errBuf = [CChar](repeating: 0, count: 256)
        let opened: OpaquePointer? = data.withUnsafeBytes { buf in
            let ptr = buf.bindMemory(to: UInt8.self).baseAddress
            return aura_c_open(ptr, data.count, &errBuf, errBuf.count)
        }
        guard let validHandle = opened else {
            throw MEError(.parsingFailure)
        }
        self.handle = validHandle
        var info = AuraCInfo()
        _ = aura_c_info(validHandle, &info)
        self.streamInfo = info
        self.sampleRate = Double(max(1, info.sample_rate))
        super.init()
    }

    deinit {
        handleLock.lock()
        if let h = handle {
            aura_c_close(h)
            handle = nil
        }
        handleLock.unlock()
    }

    func loadFileInfo(completionHandler: @escaping @Sendable (MEFileInfo?, (any Error)?) -> Void) {
        let fileInfo = MEFileInfo()
        fileInfo.duration = CMTime(value: Int64(streamInfo.total_frames), timescale: CMTimeScale(streamInfo.sample_rate))
        fileInfo.fragmentsStatus = .couldNotContainFragments
        completionHandler(fileInfo, nil)
    }

    func loadMetadata(completionHandler: @escaping @Sendable ([AVMetadataItem]?, (any Error)?) -> Void) {
        completionHandler([], nil)
    }

    func loadTrackReaders(completionHandler: @escaping @Sendable ([any METrackReader]?, (any Error)?) -> Void) {
        do {
            let reader = try AuraTrackReader(parent: self, info: streamInfo)
            completionHandler([reader], nil)
        } catch {
            completionHandler(nil, error)
        }
    }

    func readPCM(startFrame: UInt64, maxFrames: UInt64, into buffer: UnsafeMutablePointer<UInt8>, byteCapacity: Int) -> Int64 {
        handleLock.lock()
        defer { handleLock.unlock() }
        guard let h = handle else { return -1 }
        return aura_c_read_pcm(h, startFrame, maxFrames, buffer, byteCapacity)
    }
}

final class AuraTrackReader: NSObject, METrackReader {
    private unowned let parent: AuraFormatReader
    private let info: AuraCInfo
    private let formatDesc: CMAudioFormatDescription
    private let chunkFrames: UInt64 = 4096

    init(parent: AuraFormatReader, info: AuraCInfo) throws {
        self.parent = parent
        self.info = info
        let bytesPerSample = UInt32(info.bits_per_sample / 8)
        let bytesPerFrame = bytesPerSample * UInt32(info.channels)
        let flags: AudioFormatFlags = info.is_float != 0
            ? (kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked)
            : (kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked)
        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(info.sample_rate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: flags,
            mBytesPerPacket: bytesPerFrame,
            mFramesPerPacket: 1,
            mBytesPerFrame: bytesPerFrame,
            mChannelsPerFrame: UInt32(info.channels),
            mBitsPerChannel: UInt32(info.bits_per_sample),
            mReserved: 0
        )
        var desc: CMAudioFormatDescription?
        let status = CMAudioFormatDescriptionCreate(
            allocator: kCFAllocatorDefault,
            asbd: &asbd,
            layoutSize: 0,
            layout: nil,
            magicCookieSize: 0,
            magicCookie: nil,
            extensions: nil,
            formatDescriptionOut: &desc
        )
        guard status == noErr, let validDesc = desc else {
            throw MEError(.parsingFailure)
        }
        self.formatDesc = validDesc
        super.init()
    }

    func loadTrackInfo(completionHandler: @escaping @Sendable (METrackInfo?, (any Error)?) -> Void) {
        let trackInfo = METrackInfo(
            __mediaType: kCMMediaType_Audio,
            trackID: 1,
            formatDescriptions: [formatDesc]
        )
        trackInfo.isEnabled = true
        trackInfo.naturalTimescale = CMTimeScale(info.sample_rate)
        completionHandler(trackInfo, nil)
    }

    func generateSampleCursor(
        atPresentationTimeStamp presentationTimeStamp: CMTime,
        completionHandler: @escaping @Sendable ((any MESampleCursor)?, (any Error)?) -> Void
    ) {
        let secs = presentationTimeStamp.isNumeric ? presentationTimeStamp.seconds : (presentationTimeStamp == .positiveInfinity ? Double.greatestFiniteMagnitude : 0)
        let rawFrame = secs >= Double(info.total_frames) / Double(max(1, info.sample_rate))
            ? Int64(info.total_frames)
            : max(0, Int64(secs * Double(info.sample_rate)))
        let cursor = AuraSampleCursor(parent: parent, info: info, formatDesc: formatDesc, frame: UInt64(rawFrame), chunkFrames: chunkFrames)
        completionHandler(cursor, nil)
    }

    func generateSampleCursorAtFirstSampleInDecodeOrder(
        completionHandler: @escaping @Sendable ((any MESampleCursor)?, (any Error)?) -> Void
    ) {
        let cursor = AuraSampleCursor(parent: parent, info: info, formatDesc: formatDesc, frame: 0, chunkFrames: chunkFrames)
        completionHandler(cursor, nil)
    }

    func generateSampleCursorAtLastSampleInDecodeOrder(
        completionHandler: @escaping @Sendable ((any MESampleCursor)?, (any Error)?) -> Void
    ) {
        let lastStart: UInt64
        if info.total_frames == 0 {
            lastStart = 0
        } else {
            lastStart = ((info.total_frames - 1) / chunkFrames) * chunkFrames
        }
        let cursor = AuraSampleCursor(parent: parent, info: info, formatDesc: formatDesc, frame: lastStart, chunkFrames: chunkFrames)
        completionHandler(cursor, nil)
    }

    func loadUneditedDuration(completionHandler: @escaping @Sendable (CMTime, (any Error)?) -> Void) {
        completionHandler(CMTime(value: Int64(info.total_frames), timescale: CMTimeScale(info.sample_rate)), nil)
    }

    func loadTotalSampleDataLength(completionHandler: @escaping @Sendable (Int64, (any Error)?) -> Void) {
        let fb = Int64(info.channels) * Int64(info.bits_per_sample / 8)
        completionHandler(Int64(info.total_frames) * fb, nil)
    }

    func loadEstimatedDataRate(completionHandler: @escaping @Sendable (Float, (any Error)?) -> Void) {
        let bps = Float(info.sample_rate) * Float(info.channels) * Float(info.bits_per_sample)
        completionHandler(bps, nil)
    }

    func loadMetadata(completionHandler: @escaping @Sendable ([AVMetadataItem]?, (any Error)?) -> Void) {
        completionHandler([], nil)
    }
}

final class AuraSampleCursor: NSObject, MESampleCursor, NSCopying {
    private unowned let parent: AuraFormatReader
    private let info: AuraCInfo
    private let formatDesc: CMAudioFormatDescription
    private var currentFrame: UInt64
    private let chunkFrames: UInt64

    init(parent: AuraFormatReader, info: AuraCInfo, formatDesc: CMAudioFormatDescription, frame: UInt64, chunkFrames: UInt64) {
        self.parent = parent
        self.info = info
        self.formatDesc = formatDesc
        self.currentFrame = frame
        self.chunkFrames = chunkFrames
        super.init()
    }

    var presentationTimeStamp: CMTime {
        CMTime(value: Int64(currentFrame), timescale: CMTimeScale(info.sample_rate))
    }

    var decodeTimeStamp: CMTime { presentationTimeStamp }

    var currentSampleDuration: CMTime {
        let count = min(chunkFrames, info.total_frames > currentFrame ? info.total_frames - currentFrame : 0)
        return CMTime(value: Int64(count), timescale: CMTimeScale(info.sample_rate))
    }

    var currentSampleFormatDescription: CMFormatDescription? { formatDesc }

    func copy(with zone: NSZone? = nil) -> Any {
        AuraSampleCursor(parent: parent, info: info, formatDesc: formatDesc, frame: currentFrame, chunkFrames: chunkFrames)
    }

    func stepInDecodeOrder(by stepCount: Int64, completionHandler: @escaping @Sendable (Int64, (any Error)?) -> Void) {
        let delta = stepCount.multipliedReportingOverflow(by: Int64(chunkFrames))
        let target: Int64
        if delta.overflow {
            target = stepCount > 0 ? Int64(info.total_frames) : 0
        } else {
            target = max(0, min(Int64(info.total_frames), Int64(currentFrame) + delta.partialValue))
        }
        let moved = (target - Int64(currentFrame)) / Int64(chunkFrames)
        currentFrame = UInt64(target)
        completionHandler(moved, nil)
    }

    func stepInPresentationOrder(by stepCount: Int64, completionHandler: @escaping @Sendable (Int64, (any Error)?) -> Void) {
        stepInDecodeOrder(by: stepCount, completionHandler: completionHandler)
    }

    func stepByDecodeTime(_ deltaDecodeTime: CMTime, completionHandler: @escaping @Sendable (CMTime, Bool, (any Error)?) -> Void) {
        let deltaFrames = deltaDecodeTime.isNumeric ? Int64(deltaDecodeTime.seconds * Double(info.sample_rate)) : 0
        let target = max(0, min(Int64(info.total_frames), Int64(currentFrame) + deltaFrames))
        let actual = target - Int64(currentFrame)
        currentFrame = UInt64(target)
        completionHandler(CMTime(value: actual, timescale: CMTimeScale(info.sample_rate)), false, nil)
    }

    func stepByPresentationTime(_ deltaPresentationTime: CMTime, completionHandler: @escaping @Sendable (CMTime, Bool, (any Error)?) -> Void) {
        stepByDecodeTime(deltaPresentationTime, completionHandler: completionHandler)
    }

    func samplesWithEarlierDTSsMayHaveLaterPTSs(than cursor: any MESampleCursor) -> Bool {
        false
    }

    func samplesWithLaterDTSsMayHaveEarlierPTSs(than cursor: any MESampleCursor) -> Bool {
        false
    }

    func loadSampleBufferContainingSamples(
        to endSampleCursor: (any MESampleCursor)?,
        completionHandler: @escaping @Sendable (CMSampleBuffer?, (any Error)?) -> Void
    ) {
        let remaining = info.total_frames > currentFrame ? info.total_frames - currentFrame : 0
        guard remaining > 0 else {
            completionHandler(nil, MEError(.endOfStream))
            return
        }
        let take = min(chunkFrames, remaining)
        let fb = Int(info.channels) * Int(info.bits_per_sample / 8)
        let byteLen = Int(take) * fb

        var rawData = Data(count: byteLen)
        let framesGot: Int64 = rawData.withUnsafeMutableBytes { buf in
            guard let ptr = buf.bindMemory(to: UInt8.self).baseAddress else { return -1 }
            return parent.readPCM(startFrame: currentFrame, maxFrames: take, into: ptr, byteCapacity: byteLen)
        }
        guard framesGot > 0 else {
            completionHandler(nil, MEError(.parsingFailure))
            return
        }

        let actualBytes = Int(framesGot) * fb
        var blockBuf: CMBlockBuffer?
        CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: actualBytes,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: actualBytes,
            flags: 0,
            blockBufferOut: &blockBuf
        )
        guard let bb = blockBuf else {
            completionHandler(nil, MEError(.parsingFailure))
            return
        }
        rawData.withUnsafeBytes { buf in
            if let base = buf.baseAddress {
                CMBlockBufferReplaceDataBytes(with: base, blockBuffer: bb, offsetIntoDestination: 0, dataLength: actualBytes)
            }
        }
        var sampleBuf: CMSampleBuffer?
        let pts = CMTime(value: Int64(currentFrame), timescale: CMTimeScale(info.sample_rate))
        let status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: kCFAllocatorDefault,
            dataBuffer: bb,
            formatDescription: formatDesc,
            sampleCount: Int(framesGot),
            presentationTimeStamp: pts,
            packetDescriptions: nil,
            sampleBufferOut: &sampleBuf
        )
        guard status == noErr, let sb = sampleBuf else {
            completionHandler(nil, MEError(.parsingFailure))
            return
        }
        completionHandler(sb, nil)
    }
}
