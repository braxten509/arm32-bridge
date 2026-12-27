// Byte-in/byte-out TLS helper over Android's javax.net.ssl.SSLEngine for iPhone apps.
//
// Used by IosGameActivity (called over JNI from ios/src/apple_system/secure_channel/android.rs).
// Uses Android's TrustManagerFactory, SSLContext, and SSLEngine with HTTPS hostname checks on
// by default and a delegated-task gate so deferred peer verification runs before client creds.
//
// Main parts, in order: action constants, ChannelSession state, call/create/step entry points,
// handshake/read/write/close drivers, and metadata/buffer helpers.
package dev.braxten.gamebridge

import android.os.Build
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLEngine
import javax.net.ssl.SSLEngineResult

internal object IosTlsChannel {
    private const val ACTION_FEED_AND_HANDSHAKE = 1
    private const val ACTION_WRITE_PLAIN = 2
    private const val ACTION_READ_PLAIN = 3
    private const val ACTION_CLOSE = 4
    private const val ACTION_METADATA = 5
    private const val ACTION_DESTROY = 6
    private const val ACTION_VERIFY_CHAIN = 8
    private const val ACTION_APPROVE_PEER = 9

    private const val STATUS_OK = IosTlsCodec.STATUS_OK
    private const val STATUS_NEEDS_INPUT = IosTlsCodec.STATUS_NEEDS_INPUT
    private const val STATUS_NEEDS_OUTPUT = IosTlsCodec.STATUS_NEEDS_OUTPUT
    private const val STATUS_EOF = IosTlsCodec.STATUS_EOF
    private const val STATUS_WOULD_BLOCK = IosTlsCodec.STATUS_WOULD_BLOCK
    private const val STATUS_VERIFY_PEER = IosTlsCodec.STATUS_VERIFY_PEER
    private const val STATUS_ERROR_BAD_CONFIG = IosTlsCodec.STATUS_ERROR_BAD_CONFIG
    private const val STATUS_ERROR_PROTOCOL = IosTlsCodec.STATUS_ERROR_PROTOCOL

    private val nextHandle = AtomicLong(1L)
    private val sessions = ConcurrentHashMap<Long, ChannelSession>()

    private class ChannelSession(
        val engine: SSLEngine,
        val deferPeerVerification: Boolean,
        val verifyGate: IosTlsCodec.DeferredVerifyGate,
    ) {
        var incomingEncrypted: ByteBuffer = ByteBuffer.allocate(32768)
        val outgoingEncrypted = ByteArrayOutputStream()
        val incomingPlain = ByteArrayOutputStream()
        var handshakeStarted = false
        var closed = false
        var activeTaskThread: Thread? = null
        val activeTaskDone = AtomicBoolean(true)

        @Volatile
        var activeTaskError: Throwable? = null
    }

    fun call(request: ByteArray): ByteArray {
        val stream = DataInputStream(ByteArrayInputStream(request))
        val handle = stream.readLong()
        val action = stream.readInt()
        // One copy of its own, not one read through buffers: the settings of a new channel hold a private key.
        val payload = request.copyOfRange(request.size - stream.available(), request.size)
        if (action == 0) {
            try {
                return ByteBuffer.allocate(8).putLong(create(payload)).array()
            } finally {
                payload.fill(0)
                request.fill(0)
            }
        }
        return step(handle, action, if (payload.isEmpty()) null else payload)
    }

    fun create(encodedSettings: ByteArray): Long =
        try {
            val stream = DataInputStream(ByteArrayInputStream(encodedSettings))
            val flags = stream.readUnsignedByte()
            val isServer = (flags and 1) != 0
            val verifyPeer = (flags and 2) != 0
            val verifyHostname = (flags and 4) != 0
            val deferPeerVerification = (flags and 8) != 0
            val requestClientCert = (flags and 16) != 0
            val requireClientCert = (flags and 32) != 0
            val allowAnyRoot = (flags and 64) != 0

            val minProtocol = stream.readUnsignedShort()
            val maxProtocol = stream.readUnsignedShort()
            val serverName = IosTlsCodec.readString(stream)
            val alpnProtocols = IosTlsCodec.readStringList(stream)
            val cipherNames = IosTlsCodec.readStringList(stream)
            val hasCustomAnchors = stream.readUnsignedByte() != 0
            val customAnchors = if (hasCustomAnchors) IosTlsCodec.readByteArrayList(stream) else null
            val hasIdentity = stream.readUnsignedByte() != 0
            val identityChain = if (hasIdentity) IosTlsCodec.readByteArrayList(stream) else null
            val identityKey = if (hasIdentity) IosTlsCodec.readBytes(stream) else null

            val gate = IosTlsCodec.DeferredVerifyGate()
            val trustManagers =
                IosTlsCodec.buildTrustManagers(verifyPeer, allowAnyRoot, deferPeerVerification, customAnchors, gate)
            val keyManagers =
                try {
                    if (identityChain != null && identityKey != null) {
                        IosTlsCodec.buildKeyManagers(identityChain, identityKey)
                    } else {
                        null
                    }
                } finally {
                    identityKey?.fill(0)
                }

            val sslContext = SSLContext.getInstance("TLS")
            sslContext.init(keyManagers, trustManagers, null)

            val engine =
                if (!isServer && serverName.isNotEmpty()) {
                    sslContext.createSSLEngine(serverName, 443)
                } else {
                    sslContext.createSSLEngine()
                }
            engine.useClientMode = !isServer

            if (!IosTlsCodec.configureProtocols(engine, minProtocol, maxProtocol)) {
                return 0L
            }
            if (cipherNames.isNotEmpty()) {
                val supported = engine.supportedCipherSuites.toSet()
                val filtered = cipherNames.filter { it in supported }
                if (filtered.isEmpty()) {
                    return 0L
                }
                engine.enabledCipherSuites = filtered.toTypedArray()
            }

            if (isServer) {
                if (requireClientCert) {
                    engine.needClientAuth = true
                } else if (requestClientCert) {
                    engine.wantClientAuth = true
                }
            }

            val parameters = engine.sslParameters
            if (!isServer && verifyPeer && verifyHostname && !deferPeerVerification && serverName.isNotEmpty()) {
                parameters.endpointIdentificationAlgorithm = "HTTPS"
            }
            if (!isServer && serverName.isNotEmpty() && !IosTlsCodec.isNumericIp(serverName)) {
                parameters.serverNames = listOf(SNIHostName(serverName))
            }
            if (alpnProtocols.isNotEmpty() && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                parameters.applicationProtocols = alpnProtocols.toTypedArray()
            }
            engine.sslParameters = parameters

            val handle = nextHandle.getAndIncrement()
            sessions[handle] = ChannelSession(engine, deferPeerVerification, gate)
            handle
        } catch (_: Exception) {
            0L
        }

    fun step(
        handle: Long,
        action: Int,
        input: ByteArray?,
    ): ByteArray {
        if (action == ACTION_DESTROY) {
            sessions.remove(handle)?.let { releaseSession(it) }
            return IosTlsCodec.encodeReply(STATUS_OK, ByteArray(0), ByteArray(0))
        }
        if (action == ACTION_VERIFY_CHAIN) {
            return IosTlsVerify.verify(input)
        }
        val session =
            sessions[handle] ?: return IosTlsCodec.encodeReply(STATUS_ERROR_PROTOCOL, ByteArray(0), ByteArray(0))
        synchronized(session) {
            return try {
                when (action) {
                    ACTION_FEED_AND_HANDSHAKE -> handleFeedAndHandshake(session, input)
                    ACTION_WRITE_PLAIN -> handleWritePlain(session, input ?: ByteArray(0))
                    ACTION_READ_PLAIN -> handleReadPlain(session)
                    ACTION_CLOSE -> handleClose(session)
                    ACTION_METADATA -> encodeMetadata(session)
                    ACTION_APPROVE_PEER -> handleApprovePeer(session, input)
                    else -> encodeReply(STATUS_ERROR_BAD_CONFIG, ByteArray(0), ByteArray(0))
                }
            } catch (throwable: Throwable) {
                val errorStatus = IosTlsCodec.classifyThrowable(throwable)
                encodeReply(errorStatus, drainOutgoing(session), drainPlain(session))
            }
        }
    }

    private fun releaseSession(session: ChannelSession) {
        session.verifyGate.resolve(false)
        try {
            session.activeTaskThread?.join(500L)
        } catch (_: InterruptedException) {
            // Best-effort cleanup on destroy.
        }
    }

    private fun handleApprovePeer(
        session: ChannelSession,
        input: ByteArray?,
    ): ByteArray {
        val approved = input != null && input.isNotEmpty() && input[0].toInt() != 0
        session.verifyGate.resolve(approved)
        try {
            session.activeTaskThread?.join(5000L)
        } catch (_: InterruptedException) {
            return encodeReply(STATUS_ERROR_PROTOCOL, drainOutgoing(session), ByteArray(0))
        }
        session.activeTaskThread = null
        val taskError = session.activeTaskError
        session.activeTaskError = null
        if (taskError != null) {
            val status = driveHandshake(session)
            val errorStatus =
                if (status >=
                    STATUS_ERROR_BAD_CONFIG
                ) {
                    status
                } else {
                    IosTlsCodec.classifyThrowable(taskError)
                }
            return encodeReply(errorStatus, drainOutgoing(session), ByteArray(0))
        }
        val status = driveHandshake(session)
        return encodeReply(status, drainOutgoing(session), drainPlain(session))
    }

    private fun handleFeedAndHandshake(
        session: ChannelSession,
        input: ByteArray?,
    ): ByteArray {
        if (input != null && input.isNotEmpty()) {
            appendIncoming(session, input)
        }
        if (!session.handshakeStarted) {
            session.handshakeStarted = true
            session.engine.beginHandshake()
        }
        val status = driveHandshake(session)
        return encodeReply(status, drainOutgoing(session), drainPlain(session))
    }

    private fun handleWritePlain(
        session: ChannelSession,
        plainBytes: ByteArray,
    ): ByteArray {
        val source = ByteBuffer.wrap(plainBytes)
        var target =
            ByteBuffer.allocate(
                session.engine.session.packetBufferSize
                    .coerceAtLeast(16384),
            )
        var consumedTotal = 0
        while (source.hasRemaining()) {
            target.clear()
            val result = session.engine.wrap(source, target)
            if (target.position() > 0) {
                target.flip()
                val written = ByteArray(target.remaining())
                target.get(written)
                session.outgoingEncrypted.write(written)
            }
            consumedTotal += result.bytesConsumed()
            when (result.status) {
                SSLEngineResult.Status.OK -> {
                    if (result.bytesConsumed() == 0 && result.bytesProduced() == 0) {
                        val replyStatus = if (consumedTotal > 0) STATUS_OK else STATUS_WOULD_BLOCK
                        return encodeWriteReply(replyStatus, drainOutgoing(session), consumedTotal)
                    }
                }

                SSLEngineResult.Status.BUFFER_OVERFLOW -> {
                    target = ByteBuffer.allocate(target.capacity() * 2)
                }

                SSLEngineResult.Status.CLOSED -> {
                    session.closed = true
                    val replyStatus = if (consumedTotal > 0) STATUS_OK else STATUS_EOF
                    return encodeWriteReply(replyStatus, drainOutgoing(session), consumedTotal)
                }

                SSLEngineResult.Status.BUFFER_UNDERFLOW -> {
                    val replyStatus = if (consumedTotal > 0) STATUS_OK else STATUS_WOULD_BLOCK
                    return encodeWriteReply(replyStatus, drainOutgoing(session), consumedTotal)
                }
            }
        }
        return encodeWriteReply(STATUS_OK, drainOutgoing(session), consumedTotal)
    }

    private fun encodeWriteReply(
        status: Int,
        encrypted: ByteArray,
        consumed: Int,
    ): ByteArray {
        val consumedBytes = ByteBuffer.allocate(4).putInt(consumed).array()
        return encodeReply(status, encrypted, consumedBytes)
    }

    private fun handleReadPlain(session: ChannelSession): ByteArray {
        val unwrapStatus = unwrapAvailable(session)
        val plain = drainPlain(session)
        val outgoing = drainOutgoing(session)
        val replyStatus =
            when {
                plain.isNotEmpty() -> STATUS_OK
                unwrapStatus == STATUS_EOF -> STATUS_EOF
                else -> STATUS_WOULD_BLOCK
            }
        return encodeReply(replyStatus, outgoing, plain)
    }

    private fun handleClose(session: ChannelSession): ByteArray {
        session.closed = true
        session.verifyGate.resolve(false)
        session.engine.closeOutbound()
        val empty = ByteBuffer.allocate(0)
        var target =
            ByteBuffer.allocate(
                session.engine.session.packetBufferSize
                    .coerceAtLeast(16384),
            )
        while (!session.engine.isOutboundDone) {
            target.clear()
            val result = session.engine.wrap(empty, target)
            if (target.position() > 0) {
                target.flip()
                val chunk = ByteArray(target.remaining())
                target.get(chunk)
                session.outgoingEncrypted.write(chunk)
            }
            if (result.status == SSLEngineResult.Status.BUFFER_OVERFLOW) {
                target = ByteBuffer.allocate(target.capacity() * 2)
                continue
            }
            if (result.bytesProduced() == 0) {
                break
            }
        }
        return encodeReply(STATUS_OK, drainOutgoing(session), ByteArray(0))
    }

    private fun driveHandshake(session: ChannelSession): Int {
        if (session.verifyGate.waiting) {
            return STATUS_VERIFY_PEER
        }
        val empty = ByteBuffer.allocate(0)
        var packetBuffer =
            ByteBuffer.allocate(
                session.engine.session.packetBufferSize
                    .coerceAtLeast(16384),
            )
        var appBuffer =
            ByteBuffer.allocate(
                session.engine.session.applicationBufferSize
                    .coerceAtLeast(16384),
            )

        while (true) {
            when (session.engine.handshakeStatus) {
                SSLEngineResult.HandshakeStatus.FINISHED,
                SSLEngineResult.HandshakeStatus.NOT_HANDSHAKING,
                -> {
                    val unwrapStatus = unwrapAvailable(session)
                    return if (unwrapStatus == STATUS_EOF) STATUS_EOF else STATUS_OK
                }

                SSLEngineResult.HandshakeStatus.NEED_TASK -> {
                    val paused = runDelegatedTasks(session)
                    if (paused) {
                        return STATUS_VERIFY_PEER
                    }
                    val taskError = session.activeTaskError
                    session.activeTaskError = null
                    if (taskError != null) {
                        throw taskError
                    }
                }

                SSLEngineResult.HandshakeStatus.NEED_WRAP -> {
                    packetBuffer.clear()
                    val result = session.engine.wrap(empty, packetBuffer)
                    if (packetBuffer.position() > 0) {
                        packetBuffer.flip()
                        val chunk = ByteArray(packetBuffer.remaining())
                        packetBuffer.get(chunk)
                        session.outgoingEncrypted.write(chunk)
                    }
                    when (result.status) {
                        SSLEngineResult.Status.BUFFER_OVERFLOW -> {
                            packetBuffer = ByteBuffer.allocate(packetBuffer.capacity() * 2)
                        }

                        SSLEngineResult.Status.CLOSED -> {
                            return STATUS_EOF
                        }

                        else -> {
                            if (result.bytesProduced() == 0 &&
                                result.handshakeStatus == SSLEngineResult.HandshakeStatus.NEED_WRAP
                            ) {
                                return STATUS_NEEDS_OUTPUT
                            }
                        }
                    }
                }

                SSLEngineResult.HandshakeStatus.NEED_UNWRAP -> {
                    session.incomingEncrypted.flip()
                    appBuffer.clear()
                    val result = session.engine.unwrap(session.incomingEncrypted, appBuffer)
                    session.incomingEncrypted.compact()
                    if (appBuffer.position() > 0) {
                        appBuffer.flip()
                        val plainChunk = ByteArray(appBuffer.remaining())
                        appBuffer.get(plainChunk)
                        session.incomingPlain.write(plainChunk)
                    }
                    when (result.status) {
                        SSLEngineResult.Status.OK -> {
                            if (result.bytesConsumed() == 0 &&
                                result.bytesProduced() == 0 &&
                                result.handshakeStatus == SSLEngineResult.HandshakeStatus.NEED_UNWRAP
                            ) {
                                return if (session.outgoingEncrypted.size() > 0) {
                                    STATUS_NEEDS_OUTPUT
                                } else {
                                    STATUS_NEEDS_INPUT
                                }
                            }
                        }

                        SSLEngineResult.Status.BUFFER_OVERFLOW -> {
                            appBuffer = ByteBuffer.allocate(appBuffer.capacity() * 2)
                        }

                        SSLEngineResult.Status.BUFFER_UNDERFLOW -> {
                            return if (session.outgoingEncrypted.size() > 0) {
                                STATUS_NEEDS_OUTPUT
                            } else {
                                STATUS_NEEDS_INPUT
                            }
                        }

                        SSLEngineResult.Status.CLOSED -> {
                            return STATUS_EOF
                        }
                    }
                }

                else -> {
                    return STATUS_NEEDS_INPUT
                }
            }
        }
    }

    private fun runDelegatedTasks(session: ChannelSession): Boolean {
        if (!session.deferPeerVerification) {
            while (true) {
                val task = session.engine.delegatedTask ?: break
                task.run()
            }
            return false
        }
        val task = session.engine.delegatedTask ?: return false
        session.activeTaskDone.set(false)
        session.activeTaskError = null
        val worker =
            Thread {
                try {
                    task.run()
                    while (true) {
                        val next = session.engine.delegatedTask ?: break
                        next.run()
                    }
                } catch (error: Throwable) {
                    session.activeTaskError = error
                } finally {
                    session.activeTaskDone.set(true)
                    session.verifyGate.notifyTaskFinished()
                }
            }
        worker.isDaemon = true
        session.activeTaskThread = worker
        worker.start()
        val paused = session.verifyGate.waitUntilPausedOrDone { session.activeTaskDone.get() }
        if (!paused) {
            try {
                worker.join(5000L)
            } catch (_: InterruptedException) {
                // Task done or interrupted.
            }
            session.activeTaskThread = null
        }
        return paused
    }

    private fun unwrapAvailable(session: ChannelSession): Int {
        var appBuffer =
            ByteBuffer.allocate(
                session.engine.session.applicationBufferSize
                    .coerceAtLeast(16384),
            )
        while (session.incomingEncrypted.position() > 0) {
            session.incomingEncrypted.flip()
            appBuffer.clear()
            val result = session.engine.unwrap(session.incomingEncrypted, appBuffer)
            session.incomingEncrypted.compact()
            if (appBuffer.position() > 0) {
                appBuffer.flip()
                val plainChunk = ByteArray(appBuffer.remaining())
                appBuffer.get(plainChunk)
                session.incomingPlain.write(plainChunk)
            }
            when (result.status) {
                SSLEngineResult.Status.OK -> {
                    if (result.handshakeStatus == SSLEngineResult.HandshakeStatus.NEED_TASK) {
                        while (true) {
                            val task = session.engine.delegatedTask ?: break
                            task.run()
                        }
                    }
                    if (result.bytesConsumed() == 0 && result.bytesProduced() == 0) {
                        return STATUS_WOULD_BLOCK
                    }
                }

                SSLEngineResult.Status.BUFFER_OVERFLOW -> {
                    appBuffer = ByteBuffer.allocate(appBuffer.capacity() * 2)
                }

                SSLEngineResult.Status.BUFFER_UNDERFLOW -> {
                    return STATUS_WOULD_BLOCK
                }

                SSLEngineResult.Status.CLOSED -> {
                    session.closed = true
                    return STATUS_EOF
                }
            }
        }
        return if (session.closed) STATUS_EOF else STATUS_OK
    }

    private fun encodeMetadata(session: ChannelSession): ByteArray {
        val output = ByteArrayOutputStream()
        val writer = DataOutputStream(output)
        val sslSession = session.engine.session
        val protocol = sslSession?.protocol ?: ""
        val cipher = sslSession?.cipherSuite ?: ""
        val alpn =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                session.engine.applicationProtocol ?: ""
            } else {
                ""
            }
        IosTlsCodec.writeChunk(writer, protocol.toByteArray(Charsets.UTF_8))
        IosTlsCodec.writeChunk(writer, cipher.toByteArray(Charsets.UTF_8))
        IosTlsCodec.writeChunk(writer, alpn.toByteArray(Charsets.UTF_8))
        val certificates: List<ByteArray> =
            if (session.verifyGate.capturedChain.isNotEmpty()) {
                session.verifyGate.capturedChain.toList()
            } else {
                try {
                    sslSession?.peerCertificates?.map { it.encoded } ?: emptyList()
                } catch (_: Exception) {
                    emptyList()
                }
            }
        writer.writeInt(certificates.size)
        for (certificate in certificates) {
            IosTlsCodec.writeChunk(writer, certificate)
        }
        writer.flush()
        return output.toByteArray()
    }

    private fun appendIncoming(
        session: ChannelSession,
        bytes: ByteArray,
    ) {
        if (session.incomingEncrypted.remaining() < bytes.size) {
            val needed = session.incomingEncrypted.position() + bytes.size
            val grown = ByteBuffer.allocate((needed * 2).coerceAtLeast(32768))
            session.incomingEncrypted.flip()
            grown.put(session.incomingEncrypted)
            session.incomingEncrypted = grown
        }
        session.incomingEncrypted.put(bytes)
    }

    private fun drainOutgoing(session: ChannelSession): ByteArray {
        val bytes = session.outgoingEncrypted.toByteArray()
        session.outgoingEncrypted.reset()
        return bytes
    }

    private fun drainPlain(session: ChannelSession): ByteArray {
        val bytes = session.incomingPlain.toByteArray()
        session.incomingPlain.reset()
        return bytes
    }

    private fun encodeReply(
        status: Int,
        encrypted: ByteArray,
        plain: ByteArray,
    ): ByteArray = IosTlsCodec.encodeReply(status, encrypted, plain)
}
