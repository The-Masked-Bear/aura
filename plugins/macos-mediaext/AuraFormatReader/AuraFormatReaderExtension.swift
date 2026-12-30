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
        let rawLen = byteSource.fileLength
        guard rawLen > 8 && rawLen <= 512 * 1024 * 1024 else {
            throw MEError(.parsingFailure)
        }
        let fileLen = Int(rawLen)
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
        var info = AuraCInfo()
        guard aura_c_info(validHandle, &info) == 0,
              info.sample_rate >= 1,
              info.sample_rate <= UInt32(Int32.max),
              info.channels >= 1,
              info.channels <= 16,
              (info.bits_per_sample == 16 || info.bits_per_sample == 24 || info.bits_per_sample == 32),
              info.total_frames <= UInt64(Int64.max) else {
            aura_c_close(validHandle)
            throw MEError(.parsingFailure)
        }
        self.handle = validHandle
        self.streamInfo = info
        self.sampleRate = Double(info.sample_rate)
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

    func loadFileInfo(completionHandler: @escaping (MEFileInfo?, (any Error)?) -> Void) {
        let fileInfo = MEFileInfo()
        fileInfo.duration = CMTime(value: Int64(streamInfo.total_frames), timescale: CMTimeScale(streamInfo.sample_rate))
        fileInfo.fragmentsStatus = .couldNotContainFragments
        completionHandler(fileInfo, nil)
    }

    func loadMetadata(completionHandler: @escaping ([AVMetadataItem]?, (any Error)?) -> Void) {
        completionHandler([], nil)
    }

    func loadTrackReaders(completionHandler: @escaping ([any METrackReader]?, (any Error)?) -> Void) {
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
    private let parent: AuraFormatReader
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

    func loadTrackInfo(completionHandler: @escaping (METrackInfo?, (any Error)?) -> Void) {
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
        completionHandler: @escaping ((any MESampleCursor)?, (any Error)?) -> Void
    ) {
        let maxFrame = Int64(info.total_frames)
        let sr = Double(info.sample_rate)
        let clampedFrame: Int64
        if presentationTimeStamp == .positiveInfinity {
            clampedFrame = maxFrame
        } else if !presentationTimeStamp.isNumeric || !presentationTimeStamp.seconds.isFinite || presentationTimeStamp.seconds <= 0 {
            clampedFrame = 0
        } else {
            let scaled = presentationTimeStamp.seconds * sr
            if !scaled.isFinite || scaled >= Double(maxFrame) {
                clampedFrame = maxFrame
            } else {
                clampedFrame = max(0, Int64(scaled))
            }
        }
        let cursor = AuraSampleCursor(parent: parent, info: info, formatDesc: formatDesc, frame: UInt64(clampedFrame), chunkFrames: chunkFrames)
        completionHandler(cursor, nil)
    }

    func generateSampleCursorAtFirstSampleInDecodeOrder(
        completionHandler: @escaping ((any MESampleCursor)?, (any Error)?) -> Void
    ) {
        let cursor = AuraSampleCursor(parent: parent, info: info, formatDesc: formatDesc, frame: 0, chunkFrames: chunkFrames)
        completionHandler(cursor, nil)
    }

    func generateSampleCursorAtLastSampleInDecodeOrder(
        completionHandler: @escaping ((any MESampleCursor)?, (any Error)?) -> Void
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

    func loadUneditedDuration(completionHandler: @escaping (CMTime, (any Error)?) -> Void) {
        completionHandler(CMTime(value: Int64(info.total_frames), timescale: CMTimeScale(info.sample_rate)), nil)
    }

    func loadTotalSampleDataLength(completionHandler: @escaping (Int64, (any Error)?) -> Void) {
        let fb = Int64(info.channels) * Int64(info.bits_per_sample / 8)
        let prod = Int64(info.total_frames).multipliedReportingOverflow(by: fb)
        completionHandler(prod.overflow ? Int64.max : prod.partialValue, nil)
    }

    func loadEstimatedDataRate(completionHandler: @escaping (Float, (any Error)?) -> Void) {
        let bps = Float(info.sample_rate) * Float(info.channels) * Float(info.bits_per_sample)
        completionHandler(bps, nil)
    }

    func loadMetadata(completionHandler: @escaping ([AVMetadataItem]?, (any Error)?) -> Void) {
        completionHandler([], nil)
    }
}

final class AuraSampleCursor: NSObject, MESampleCursor, NSCopying {
    private let parent: AuraFormatReader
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

    func stepInDecodeOrder(by stepCount: Int64, completionHandler: @escaping (Int64, (any Error)?) -> Void) {
        let cur = Int64(currentFrame)
        let total = Int64(info.total_frames)
        let chunk = Int64(chunkFrames)
        let delta = stepCount.multipliedReportingOverflow(by: chunk)
        let target: Int64
        if delta.overflow {
            target = stepCount > 0 ? total : 0
        } else {
            let sum = cur.addingReportingOverflow(delta.partialValue)
            if sum.overflow {
                target = delta.partialValue > 0 ? total : 0
            } else {
                target = max(0, min(total, sum.partialValue))
            }
        }
        let diff = target - cur
        let moved: Int64
        if diff > 0 {
            moved = (diff + chunk - 1) / chunk
        } else if diff < 0 {
            moved = -(((-diff) + chunk - 1) / chunk)
        } else {
            moved = 0
        }
        currentFrame = UInt64(target)
        completionHandler(moved, nil)
    }

    func stepInPresentationOrder(by stepCount: Int64, completionHandler: @escaping (Int64, (any Error)?) -> Void) {
        stepInDecodeOrder(by: stepCount, completionHandler: completionHandler)
    }

    func stepByDecodeTime(_ deltaDecodeTime: CMTime, completionHandler: @escaping (CMTime, Bool, (any Error)?) -> Void) {
        let cur = Int64(currentFrame)
        let total = Int64(info.total_frames)
        var target = cur
        if deltaDecodeTime.isNumeric && deltaDecodeTime.seconds.isFinite {
            let scaled = deltaDecodeTime.seconds * Double(info.sample_rate)
            if scaled.isFinite {
                let deltaFrames = scaled >= Double(Int64.max / 2) ? total : (scaled <= Double(Int64.min / 2) ? -total : Int64(scaled))
                let sum = cur.addingReportingOverflow(deltaFrames)
                if sum.overflow {
                    target = deltaFrames > 0 ? total : 0
                } else {
                    target = max(0, min(total, sum.partialValue))
                }
            }
        }
        let actual = target - cur
        currentFrame = UInt64(target)
        completionHandler(CMTime(value: actual, timescale: CMTimeScale(info.sample_rate)), false, nil)
    }

    func stepByPresentationTime(_ deltaPresentationTime: CMTime, completionHandler: @escaping (CMTime, Bool, (any Error)?) -> Void) {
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
        completionHandler: @escaping (CMSampleBuffer?, (any Error)?) -> Void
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
        let bbStatus = CMBlockBufferCreateWithMemoryBlock(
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
        guard bbStatus == kCMBlockBufferNoErr, let bb = blockBuf else {
            completionHandler(nil, MEError(.parsingFailure))
            return
        }
        var replaceStatus: OSStatus = kCMBlockBufferNoErr
        rawData.withUnsafeBytes { buf in
            if let base = buf.baseAddress {
                replaceStatus = CMBlockBufferReplaceDataBytes(with: base, blockBuffer: bb, offsetIntoDestination: 0, dataLength: actualBytes)
            }
        }
        guard replaceStatus == kCMBlockBufferNoErr else {
            completionHandler(nil, MEError(.parsingFailure))
            return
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
