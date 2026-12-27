// Names the C calls for byte streams, archive streams and their callbacks.
//
// Used by the stream classes.
// Uses the system's Apple Archive functions, called by their plain names.
//
// Main parts, in order: callback kinds, byte streams, and archive streams.

// The C headers hide these from Swift, so they are declared here with plain argument kinds.

typealias MessageCallback = @convention(c) (
    UnsafeMutableRawPointer?, UInt32, UnsafePointer<CChar>?, UnsafeMutableRawPointer?
) -> Int32
typealias CloseCallback = @convention(c) (UnsafeMutableRawPointer?) -> Int32
typealias CancelCallback = @convention(c) (UnsafeMutableRawPointer?) -> Void
typealias ReadCallback = @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?, Int) -> Int
typealias WriteCallback = @convention(c) (UnsafeMutableRawPointer?, UnsafeRawPointer?, Int) -> Int
typealias ReadAtCallback = @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?, Int, Int64) -> Int
typealias WriteAtCallback = @convention(c) (UnsafeMutableRawPointer?, UnsafeRawPointer?, Int, Int64) -> Int
typealias SeekCallback = @convention(c) (UnsafeMutableRawPointer?, Int64, Int32) -> Int64
typealias WriteHeaderCallback = @convention(c) (UnsafeMutableRawPointer?, OpaquePointer?) -> Int32
typealias WriteBlobCallback = @convention(c) (UnsafeMutableRawPointer?, UInt32, UnsafeRawPointer?, Int) -> Int32
typealias ReadHeaderCallback = @convention(c) (
    UnsafeMutableRawPointer?, UnsafeMutablePointer<OpaquePointer?>?
) -> Int32
typealias ReadBlobCallback = @convention(c) (UnsafeMutableRawPointer?, UInt32, UnsafeMutableRawPointer?, Int) -> Int32

@_silgen_name("AAFileStreamOpenWithPath")
func aaFileStream(_ path: UnsafePointer<CChar>, _ flags: Int32, _ mode: UInt16) -> OpaquePointer?
@_silgen_name("AAFileStreamOpenWithFD")
func aaDescriptorStream(_ descriptor: Int32, _ closes: Int32) -> OpaquePointer?
@_silgen_name("AATemporaryFileStreamOpen")
func aaTemporaryStream() -> OpaquePointer?
@_silgen_name("AACompressionOutputStreamOpen")
func aaCompressionStream(
    _ target: OpaquePointer, _ algorithm: UInt32, _ blockSize: Int, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AACompressionOutputStreamOpenExisting")
func aaAppendingStream(_ target: OpaquePointer, _ flags: UInt64, _ threads: Int32) -> OpaquePointer?
@_silgen_name("AADecompressionInputStreamOpen")
func aaDecompressionStream(_ source: OpaquePointer, _ flags: UInt64, _ threads: Int32) -> OpaquePointer?
@_silgen_name("AADecompressionRandomAccessInputStreamOpen")
func aaRandomAccessStream(
    _ source: OpaquePointer, _ limit: Int, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AASharedBufferPipeOpen")
func aaPipe(
    _ output: UnsafeMutablePointer<OpaquePointer?>, _ input: UnsafeMutablePointer<OpaquePointer?>, _ capacity: Int
) -> Int32

@_silgen_name("AAByteStreamRead")
func aaRead(_ stream: OpaquePointer, _ buffer: UnsafeMutableRawPointer?, _ count: Int) -> Int
@_silgen_name("AAByteStreamPRead")
func aaReadAt(_ stream: OpaquePointer, _ buffer: UnsafeMutableRawPointer?, _ count: Int, _ offset: Int64) -> Int
@_silgen_name("AAByteStreamWrite")
func aaWrite(_ stream: OpaquePointer, _ buffer: UnsafeRawPointer?, _ count: Int) -> Int
@_silgen_name("AAByteStreamPWrite")
func aaWriteAt(_ stream: OpaquePointer, _ buffer: UnsafeRawPointer?, _ count: Int, _ offset: Int64) -> Int
@_silgen_name("AAByteStreamSeek")
func aaSeek(_ stream: OpaquePointer, _ offset: Int64, _ origin: Int32) -> Int64
@_silgen_name("AAByteStreamCancel")
func aaCancel(_ stream: OpaquePointer)
@_silgen_name("AAByteStreamClose")
@discardableResult func aaClose(_ stream: OpaquePointer) -> Int32

@_silgen_name("AACustomByteStreamOpen")
func aaCustomStream() -> OpaquePointer?
@_silgen_name("AACustomByteStreamSetData")
func aaSetData(_ stream: OpaquePointer, _ data: UnsafeMutableRawPointer)
@_silgen_name("AACustomByteStreamSetCloseProc")
func aaSetClose(_ stream: OpaquePointer, _ callback: CloseCallback)
@_silgen_name("AACustomByteStreamSetCancelProc")
func aaSetCancel(_ stream: OpaquePointer, _ callback: CancelCallback)
@_silgen_name("AACustomByteStreamSetReadProc")
func aaSetRead(_ stream: OpaquePointer, _ callback: ReadCallback)
@_silgen_name("AACustomByteStreamSetWriteProc")
func aaSetWrite(_ stream: OpaquePointer, _ callback: WriteCallback)
@_silgen_name("AACustomByteStreamSetPReadProc")
func aaSetReadAt(_ stream: OpaquePointer, _ callback: ReadAtCallback)
@_silgen_name("AACustomByteStreamSetPWriteProc")
func aaSetWriteAt(_ stream: OpaquePointer, _ callback: WriteAtCallback)
@_silgen_name("AACustomByteStreamSetSeekProc")
func aaSetSeek(_ stream: OpaquePointer, _ callback: SeekCallback)

@_silgen_name("AAEncodeArchiveOutputStreamOpen")
func aaEncodeStream(
    _ stream: OpaquePointer, _ context: UnsafeMutableRawPointer?, _ callback: MessageCallback?,
    _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AADecodeArchiveInputStreamOpen")
func aaDecodeStream(
    _ stream: OpaquePointer, _ context: UnsafeMutableRawPointer?, _ callback: MessageCallback?,
    _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AAExtractArchiveOutputStreamOpen")
func aaExtractStream(
    _ directory: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer?, _ callback: MessageCallback?,
    _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AAConvertArchiveOutputStreamOpen")
func aaConvertStream(
    _ stream: OpaquePointer, _ inserted: OpaquePointer, _ removed: OpaquePointer,
    _ context: UnsafeMutableRawPointer?, _ callback: MessageCallback?, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?

@_silgen_name("AAArchiveStreamWriteHeader")
func aaWriteHeader(_ stream: OpaquePointer, _ header: OpaquePointer) -> Int32
@_silgen_name("AAArchiveStreamWriteBlob")
func aaWriteBlob(_ stream: OpaquePointer, _ key: UInt32, _ buffer: UnsafeRawPointer?, _ count: Int) -> Int32
@_silgen_name("AAArchiveStreamReadHeader")
func aaReadHeader(_ stream: OpaquePointer, _ header: UnsafeMutablePointer<OpaquePointer?>) -> Int32
@_silgen_name("AAArchiveStreamReadBlob")
func aaReadBlob(_ stream: OpaquePointer, _ key: UInt32, _ buffer: UnsafeMutableRawPointer?, _ count: Int) -> Int32
@_silgen_name("AAArchiveStreamCancel")
func aaCancelArchive(_ stream: OpaquePointer)
@_silgen_name("AAArchiveStreamClose")
@discardableResult func aaCloseArchive(_ stream: OpaquePointer) -> Int32
@_silgen_name("AAArchiveStreamProcess")
func aaProcess(
    _ input: OpaquePointer, _ output: OpaquePointer, _ context: UnsafeMutableRawPointer?,
    _ callback: MessageCallback?, _ flags: UInt64, _ threads: Int32
) -> Int
@_silgen_name("AAPathListCreateWithDirectoryContents")
func aaPathList(
    _ directory: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>?, _ context: UnsafeMutableRawPointer?,
    _ callback: MessageCallback?, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AAPathListDestroy")
func aaDestroyPathList(_ list: OpaquePointer)
@_silgen_name("AAArchiveStreamWritePathList")
func aaWritePathList(
    _ stream: OpaquePointer, _ list: OpaquePointer, _ keys: OpaquePointer, _ directory: UnsafePointer<CChar>,
    _ context: UnsafeMutableRawPointer?, _ callback: MessageCallback?, _ flags: UInt64, _ threads: Int32
) -> Int32

@_silgen_name("AACustomArchiveStreamOpen")
func aaCustomArchiveStream() -> OpaquePointer?
@_silgen_name("AACustomArchiveStreamSetData")
func aaSetArchiveData(_ stream: OpaquePointer, _ data: UnsafeMutableRawPointer)
@_silgen_name("AACustomArchiveStreamSetCloseProc")
func aaSetArchiveClose(_ stream: OpaquePointer, _ callback: CloseCallback)
@_silgen_name("AACustomArchiveStreamSetCancelProc")
func aaSetArchiveCancel(_ stream: OpaquePointer, _ callback: CancelCallback)
@_silgen_name("AACustomArchiveStreamSetWriteHeaderProc")
func aaSetWriteHeader(_ stream: OpaquePointer, _ callback: WriteHeaderCallback)
@_silgen_name("AACustomArchiveStreamSetWriteBlobProc")
func aaSetWriteBlob(_ stream: OpaquePointer, _ callback: WriteBlobCallback)
@_silgen_name("AACustomArchiveStreamSetReadHeaderProc")
func aaSetReadHeader(_ stream: OpaquePointer, _ callback: ReadHeaderCallback)
@_silgen_name("AACustomArchiveStreamSetReadBlobProc")
func aaSetReadBlob(_ stream: OpaquePointer, _ callback: ReadBlobCallback)
