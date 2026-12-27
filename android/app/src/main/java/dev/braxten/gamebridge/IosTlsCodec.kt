// Trust/key manager builders, binary framing helpers, and error mapping for IosTlsChannel.
//
// Used by IosTlsChannel and IosTlsVerify so session driving and certificate/key/wire codecs
// stay in separate concise files under STRUCTURE.md's line limit.
//
// Uses Android's standard java.security and javax.net.ssl APIs; classifies failures by
// exception class and CertPathValidatorException.BasicReason rather than string matching.
// Main parts, in order: status/version constants, trust/key managers, wire codecs, error mapping.
package dev.braxten.gamebridge

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.net.InetAddress
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.cert.CertPathValidatorException
import java.security.cert.CertificateException
import java.security.cert.CertificateExpiredException
import java.security.cert.CertificateFactory
import java.security.cert.CertificateNotYetValidException
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.interfaces.RSAPublicKey
import java.security.spec.PKCS8EncodedKeySpec
import javax.net.ssl.KeyManager
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLEngine
import javax.net.ssl.SSLException
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.TrustManager
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

internal object IosTlsCodec {
    const val STATUS_OK = 0
    const val STATUS_NEEDS_INPUT = 1
    const val STATUS_NEEDS_OUTPUT = 2
    const val STATUS_EOF = 3
    const val STATUS_WOULD_BLOCK = 4
    const val STATUS_VERIFY_PEER = 5
    const val STATUS_ERROR_BAD_CONFIG = 10
    const val STATUS_ERROR_CERT_EXPIRED = 11
    const val STATUS_ERROR_CERT_NOT_YET_VALID = 12
    const val STATUS_ERROR_HOSTNAME_MISMATCH = 13
    const val STATUS_ERROR_UNKNOWN_ROOT = 14
    const val STATUS_ERROR_CERT_CHAIN = 15
    const val STATUS_ERROR_HANDSHAKE = 16
    const val STATUS_ERROR_PROTOCOL = 17
    const val STATUS_ERROR_WEAK_KEY = 18
    const val STATUS_ERROR_REVOKED = 19

    const val TLS_VERSION_1_0 = 0x0301
    const val TLS_VERSION_1_1 = 0x0302
    const val TLS_VERSION_1_2 = 0x0303
    const val TLS_VERSION_1_3 = 0x0304

    private const val MIN_RSA_BITS = 2048
    private const val MIN_EC_BITS = 224

    class DeferredVerifyGate {
        private val monitor = Object()
        var waiting = false
            private set
        var decision: Boolean? = null
            private set
        val capturedChain = mutableListOf<ByteArray>()

        fun awaitDecision(chain: Array<out X509Certificate>?) {
            synchronized(monitor) {
                capturedChain.clear()
                if (chain != null) {
                    for (certificate in chain) {
                        capturedChain.add(certificate.encoded)
                    }
                }
                waiting = true
                monitor.notifyAll()
                while (decision == null) {
                    try {
                        monitor.wait()
                    } catch (_: InterruptedException) {
                        decision = false
                        break
                    }
                }
                waiting = false
                if (decision != true) {
                    throw CertificateException("Peer rejected by verify block")
                }
            }
        }

        fun waitUntilPausedOrDone(isTaskFinished: () -> Boolean): Boolean {
            synchronized(monitor) {
                while (!waiting && !isTaskFinished()) {
                    try {
                        monitor.wait(20L)
                    } catch (_: InterruptedException) {
                        return false
                    }
                }
                return waiting
            }
        }

        fun notifyTaskFinished() {
            synchronized(monitor) {
                monitor.notifyAll()
            }
        }

        fun resolve(approved: Boolean) {
            synchronized(monitor) {
                decision = approved
                monitor.notifyAll()
            }
        }
    }

    fun buildTrustManagers(
        verifyPeer: Boolean,
        allowAnyRoot: Boolean,
        deferPeerVerification: Boolean,
        customAnchors: List<ByteArray>?,
        gate: DeferredVerifyGate,
    ): Array<TrustManager> {
        if (deferPeerVerification) {
            val deferredManager =
                object : X509TrustManager {
                    override fun checkClientTrusted(
                        chain: Array<out X509Certificate>?,
                        authType: String?,
                    ) {
                        gate.awaitDecision(chain)
                    }

                    override fun checkServerTrusted(
                        chain: Array<out X509Certificate>?,
                        authType: String?,
                    ) {
                        gate.awaitDecision(chain)
                    }

                    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
                }
            return arrayOf(deferredManager)
        }
        if (!verifyPeer) {
            val captureOnly =
                object : X509TrustManager {
                    override fun checkClientTrusted(
                        chain: Array<out X509Certificate>?,
                        authType: String?,
                    ) {
                        recordChain(chain, gate)
                    }

                    override fun checkServerTrusted(
                        chain: Array<out X509Certificate>?,
                        authType: String?,
                    ) {
                        recordChain(chain, gate)
                    }

                    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
                }
            return arrayOf(captureOnly)
        }
        if (allowAnyRoot) {
            val anyRootManager =
                object : X509TrustManager {
                    override fun checkClientTrusted(
                        chain: Array<out X509Certificate>?,
                        authType: String?,
                    ) {
                        validateChainWithoutAnchor(chain, gate)
                    }

                    override fun checkServerTrusted(
                        chain: Array<out X509Certificate>?,
                        authType: String?,
                    ) {
                        validateChainWithoutAnchor(chain, gate)
                    }

                    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
                }
            return arrayOf(anyRootManager)
        }
        val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        if (customAnchors != null) {
            val keyStore = KeyStore.getInstance(KeyStore.getDefaultType())
            keyStore.load(null, null)
            val certificateFactory = CertificateFactory.getInstance("X.509")
            customAnchors.forEachIndexed { index, der ->
                val parsed = certificateFactory.generateCertificate(ByteArrayInputStream(der))
                keyStore.setCertificateEntry("anchor-$index", parsed)
            }
            factory.init(keyStore)
        } else {
            factory.init(null as KeyStore?)
        }
        val delegate = factory.trustManagers.filterIsInstance<X509TrustManager>().first()
        val wrapped =
            object : X509TrustManager {
                override fun checkClientTrusted(
                    chain: Array<out X509Certificate>?,
                    authType: String?,
                ) {
                    recordChain(chain, gate)
                    checkKeyStrength(chain)
                    delegate.checkClientTrusted(chain, authType)
                }

                override fun checkServerTrusted(
                    chain: Array<out X509Certificate>?,
                    authType: String?,
                ) {
                    recordChain(chain, gate)
                    checkKeyStrength(chain)
                    delegate.checkServerTrusted(chain, authType)
                }

                override fun getAcceptedIssuers(): Array<X509Certificate> = delegate.acceptedIssuers
            }
        return arrayOf(wrapped)
    }

    private fun validateChainWithoutAnchor(
        chain: Array<out X509Certificate>?,
        gate: DeferredVerifyGate,
    ) {
        recordChain(chain, gate)
        if (chain.isNullOrEmpty()) {
            throw CertificateException("Empty peer certificate chain")
        }
        checkKeyStrength(chain)
        for (certificate in chain) {
            certificate.checkValidity()
        }
        val topAnchor = chain.last()
        val keyStore = KeyStore.getInstance(KeyStore.getDefaultType())
        keyStore.load(null, null)
        keyStore.setCertificateEntry("peer-root", topAnchor)
        val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        factory.init(keyStore)
        val manager = factory.trustManagers.filterIsInstance<X509TrustManager>().first()
        manager.checkServerTrusted(chain, "RSA")
    }

    private fun checkKeyStrength(chain: Array<out X509Certificate>?) {
        if (chain == null) return
        for (cert in chain) {
            val weak =
                when (val key = cert.publicKey) {
                    is RSAPublicKey -> key.modulus.bitLength() < MIN_RSA_BITS
                    is ECPublicKey -> key.params.order.bitLength() < MIN_EC_BITS
                    else -> false
                }
            if (weak) {
                throw CertPathValidatorException(
                    "Weak key",
                    null,
                    null,
                    -1,
                    CertPathValidatorException.BasicReason.ALGORITHM_CONSTRAINED,
                )
            }
        }
    }

    private fun recordChain(
        chain: Array<out X509Certificate>?,
        gate: DeferredVerifyGate,
    ) {
        gate.capturedChain.clear()
        if (chain != null) {
            for (certificate in chain) {
                gate.capturedChain.add(certificate.encoded)
            }
        }
    }

    fun buildKeyManagers(
        certificateChainDer: List<ByteArray>,
        privateKeyDer: ByteArray,
    ): Array<KeyManager> {
        val certificateFactory = CertificateFactory.getInstance("X.509")
        val certificates =
            certificateChainDer
                .map { der ->
                    certificateFactory.generateCertificate(ByteArrayInputStream(der))
                }.toTypedArray()
        val privateKey = parsePrivateKey(privateKeyDer)
        val keyStore = KeyStore.getInstance(KeyStore.getDefaultType())
        keyStore.load(null, null)
        val password = CharArray(0)
        keyStore.setKeyEntry("identity", privateKey, password, certificates)
        val factory = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
        factory.init(keyStore, password)
        return factory.keyManagers
    }

    private fun parsePrivateKey(der: ByteArray): PrivateKey {
        val spec = PKCS8EncodedKeySpec(der)
        return try {
            KeyFactory.getInstance("RSA").generatePrivate(spec)
        } catch (_: Exception) {
            KeyFactory.getInstance("EC").generatePrivate(spec)
        }
    }

    fun configureProtocols(
        engine: SSLEngine,
        minProtocol: Int,
        maxProtocol: Int,
    ): Boolean {
        val effectiveMin = if (minProtocol == 0) TLS_VERSION_1_2 else minProtocol
        val effectiveMax = if (maxProtocol == 0) TLS_VERSION_1_3 else maxProtocol
        if (effectiveMin > effectiveMax) {
            return false
        }
        val supported = engine.supportedProtocols.toSet()
        val wanted = mutableListOf<String>()
        val candidates =
            listOf(
                TLS_VERSION_1_0 to "TLSv1",
                TLS_VERSION_1_1 to "TLSv1.1",
                TLS_VERSION_1_2 to "TLSv1.2",
                TLS_VERSION_1_3 to "TLSv1.3",
            )
        for ((version, name) in candidates) {
            if (version in effectiveMin..effectiveMax && name in supported) {
                wanted.add(name)
            }
        }
        if (wanted.isEmpty()) {
            return false
        }
        engine.enabledProtocols = wanted.toTypedArray()
        return true
    }

    fun encodeReply(
        status: Int,
        encrypted: ByteArray,
        plain: ByteArray,
    ): ByteArray {
        val output = ByteArrayOutputStream(1 + 8 + encrypted.size + plain.size)
        val writer = DataOutputStream(output)
        writer.writeByte(status)
        writeChunk(writer, encrypted)
        writeChunk(writer, plain)
        writer.flush()
        return output.toByteArray()
    }

    fun writeChunk(
        writer: DataOutputStream,
        bytes: ByteArray,
    ) {
        writer.writeInt(bytes.size)
        if (bytes.isNotEmpty()) {
            writer.write(bytes)
        }
    }

    fun readBytes(stream: DataInputStream): ByteArray {
        val length = stream.readInt().coerceAtLeast(0)
        val bytes = ByteArray(length)
        stream.readFully(bytes)
        return bytes
    }

    fun readString(stream: DataInputStream): String = String(readBytes(stream), Charsets.UTF_8)

    fun readStringList(stream: DataInputStream): List<String> {
        val count = stream.readInt().coerceAtLeast(0)
        return List(count) { readString(stream) }
    }

    fun readByteArrayList(stream: DataInputStream): List<ByteArray> {
        val count = stream.readInt().coerceAtLeast(0)
        return List(count) { readBytes(stream) }
    }

    fun isNumericIp(host: String): Boolean {
        val looksNumeric = host.contains(':') || host.all { it.isDigit() || it == '.' }
        if (!looksNumeric) return false
        return try {
            InetAddress.getByName(host)
            true
        } catch (_: Exception) {
            false
        }
    }

    fun classifyThrowable(throwable: Throwable): Int {
        var current: Throwable? = throwable
        while (current != null) {
            when (current) {
                is CertificateExpiredException -> {
                    return STATUS_ERROR_CERT_EXPIRED
                }

                is CertificateNotYetValidException -> {
                    return STATUS_ERROR_CERT_NOT_YET_VALID
                }

                is CertPathValidatorException -> {
                    return when (current.reason) {
                        CertPathValidatorException.BasicReason.EXPIRED -> STATUS_ERROR_CERT_EXPIRED
                        CertPathValidatorException.BasicReason.NOT_YET_VALID -> STATUS_ERROR_CERT_NOT_YET_VALID
                        CertPathValidatorException.BasicReason.REVOKED -> STATUS_ERROR_REVOKED
                        CertPathValidatorException.BasicReason.ALGORITHM_CONSTRAINED -> STATUS_ERROR_WEAK_KEY
                        else -> STATUS_ERROR_UNKNOWN_ROOT
                    }
                }

                is SSLPeerUnverifiedException -> {
                    return STATUS_ERROR_HOSTNAME_MISMATCH
                }

                is CertificateException -> {
                    return STATUS_ERROR_CERT_CHAIN
                }

                is SSLHandshakeException -> {
                    return STATUS_ERROR_HANDSHAKE
                }

                is SSLException -> {
                    return STATUS_ERROR_PROTOCOL
                }
            }
            current = current.cause
        }
        return STATUS_ERROR_PROTOCOL
    }

    fun generateRsaPrivateKey(input: ByteArray?): ByteArray =
        try {
            if (input == null || input.size < 4) {
                encodeReply(STATUS_ERROR_BAD_CONFIG, ByteArray(0), ByteArray(0))
            } else {
                val bits = DataInputStream(ByteArrayInputStream(input)).readInt()
                val generator = KeyPairGenerator.getInstance("RSA")
                generator.initialize(bits)
                val encoded = generator.generateKeyPair().private.encoded
                encodeReply(STATUS_OK, encoded, ByteArray(0))
            }
        } catch (_: Throwable) {
            encodeReply(STATUS_ERROR_BAD_CONFIG, ByteArray(0), ByteArray(0))
        }
}
