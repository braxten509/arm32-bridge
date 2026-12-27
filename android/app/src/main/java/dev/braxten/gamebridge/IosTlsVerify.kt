// Platform X.509 chain verifier for iOS SecTrust on Android using PKIX CertPathValidator.
//
// Used by IosTlsChannel (ACTION_VERIFY_CHAIN) so SecTrust evaluation uses Android's maintained
// PKIX CertPathValidator, TrustManagerFactory system anchors, and PKIXRevocationChecker instead
// of hand-rolled certificate chain logic.
//
// Uses java.security.cert (CertPathValidator, PKIXParameters, PKIXRevocationChecker) and
// javax.net.ssl.TrustManagerFactory.
// Main parts, in order: failure-flag constants, verify entry point, anchor/purpose/hostname/key
// checks, and structured PKIX exception classification.
package dev.braxten.gamebridge

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.net.InetAddress
import java.security.KeyStore
import java.security.cert.CertPathValidator
import java.security.cert.CertPathValidatorException
import java.security.cert.CertificateExpiredException
import java.security.cert.CertificateFactory
import java.security.cert.CertificateNotYetValidException
import java.security.cert.PKIXCertPathValidatorResult
import java.security.cert.PKIXParameters
import java.security.cert.PKIXRevocationChecker
import java.security.cert.TrustAnchor
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.interfaces.RSAPublicKey
import java.util.Date
import java.util.EnumSet
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

internal object IosTlsVerify {
    private const val POLICY_BASIC_X509 = 0
    private const val POLICY_SSL_SERVER = 1
    private const val POLICY_SSL_CLIENT = 2
    private const val POLICY_REVOCATION = 3

    private const val FAILURE_UNTRUSTED_ROOT = 1 shl 0
    private const val FAILURE_EXPIRED = 1 shl 1
    private const val FAILURE_HOSTNAME_MISMATCH = 1 shl 2
    private const val FAILURE_EXTENDED_USAGE = 1 shl 3
    private const val FAILURE_WEAK_KEY = 1 shl 4
    private const val FAILURE_REVOKED = 1 shl 5
    private const val FAILURE_REVOCATION_INCOMPLETE = 1 shl 6

    private const val REVOCATION_OCSP_METHOD = 1 shl 0
    private const val REVOCATION_CRL_METHOD = 1 shl 1
    private const val REVOCATION_REQUIRE_POSITIVE = 1 shl 3

    private const val OID_SERVER_AUTH = "1.3.6.1.5.5.7.3.1"
    private const val OID_CLIENT_AUTH = "1.3.6.1.5.5.7.3.2"
    private const val MIN_RSA_BITS = 2048
    private const val MIN_EC_BITS = 224

    fun verify(input: ByteArray?): ByteArray {
        if (input == null || input.isEmpty()) {
            return encodeOutcome(FAILURE_UNTRUSTED_ROOT, true, emptyList())
        }
        return try {
            val stream = DataInputStream(ByteArrayInputStream(input))
            val certDers = IosTlsCodec.readByteArrayList(stream)
            val policyCount = stream.readInt().coerceAtLeast(0)
            val policies = mutableListOf<Triple<Int, String, Long>>()
            repeat(policyCount) {
                val kind = stream.readUnsignedByte()
                val host = IosTlsCodec.readString(stream)
                val flags = stream.readLong()
                policies.add(Triple(kind, host, flags))
            }
            val hasCustomAnchors = stream.readUnsignedByte() != 0
            val customAnchorsDer = if (hasCustomAnchors) IosTlsCodec.readByteArrayList(stream) else null
            val anchorOnly = stream.readUnsignedByte() != 0
            val hasDate = stream.readUnsignedByte() != 0
            val verifyDateUnix = if (hasDate) stream.readLong() else null
            val ocspResponses = IosTlsCodec.readByteArrayList(stream)

            evaluateChain(certDers, policies, customAnchorsDer, anchorOnly, verifyDateUnix, ocspResponses)
        } catch (_: Throwable) {
            encodeOutcome(FAILURE_UNTRUSTED_ROOT, true, emptyList())
        }
    }

    private fun evaluateChain(
        certDers: List<ByteArray>,
        policies: List<Triple<Int, String, Long>>,
        customAnchorsDer: List<ByteArray>?,
        anchorOnly: Boolean,
        verifyDateUnix: Long?,
        ocspResponses: List<ByteArray>,
    ): ByteArray {
        val factory = CertificateFactory.getInstance("X.509")
        val given =
            certDers.map { der ->
                factory.generateCertificate(ByteArrayInputStream(der)) as X509Certificate
            }
        if (given.isEmpty()) {
            return encodeOutcome(FAILURE_UNTRUSTED_ROOT, true, emptyList())
        }
        var certs = orderedFromLeaf(given)
        val anchors = buildTrustAnchors(factory, customAnchorsDer, anchorOnly)
        var failures = 0
        var fatal = false
        var verifiedChain: List<ByteArray> = emptyList()

        val leaf = certs.first()
        for ((kind, host, _) in policies) {
            if (kind == POLICY_SSL_SERVER || kind == POLICY_SSL_CLIENT) {
                if (host.isNotEmpty() && !matchesHostOrIp(leaf, host)) {
                    failures = failures or FAILURE_HOSTNAME_MISMATCH
                }
                val requiredOid = if (kind == POLICY_SSL_SERVER) OID_SERVER_AUTH else OID_CLIENT_AUTH
                if (!allowsPurpose(leaf, requiredOid)) {
                    failures = failures or FAILURE_EXTENDED_USAGE
                }
            }
        }
        if (certs.any { isWeakKey(it) }) {
            failures = failures or FAILURE_WEAK_KEY
        }

        val checkDate = verifyDateUnix?.let { Date(it * 1000L) }
        if (anchors.isEmpty()) {
            failures = failures or FAILURE_UNTRUSTED_ROOT
        } else {
            try {
                val (path, result) = validatePath(factory, certs, anchors, checkDate)
                certs = path
                val fullChain = mutableListOf<ByteArray>()
                for (cert in certs) {
                    fullChain.add(cert.encoded)
                }
                result.trustAnchor?.trustedCert?.let { anchor ->
                    if (fullChain.none { it.contentEquals(anchor.encoded) }) {
                        fullChain.add(anchor.encoded)
                    }
                }
                verifiedChain = fullChain
            } catch (error: CertPathValidatorException) {
                val (bits, isFatal) = classifyPkixException(error)
                failures = failures or bits
                fatal = fatal || isFatal
            } catch (_: Throwable) {
                failures = failures or FAILURE_UNTRUSTED_ROOT
            }
        }

        val (revocationFailures, revocationFatal) =
            evaluateRevocation(factory, certs, anchors, policies, checkDate, ocspResponses)
        failures = failures or revocationFailures
        fatal = fatal || revocationFatal

        return encodeOutcome(failures, fatal, verifiedChain)
    }

    /** The leaf and then each certificate's issuer, as far as the server sent them; servers mix them up or add others. */
    private fun orderedFromLeaf(given: List<X509Certificate>): List<X509Certificate> {
        val ordered = mutableListOf(given.first())
        while (true) {
            val last = ordered.last()
            if (last.subjectX500Principal == last.issuerX500Principal) return ordered
            val issuer = given.firstOrNull { it.subjectX500Principal == last.issuerX500Principal && it !in ordered }
            ordered.add(issuer ?: return ordered)
        }
    }

    /**
     * Validates the whole chain, or else the longest part from the leaf on that a trusted root signed: the rest may
     * lead to an old root this phone no longer has. Throws what was wrong with the whole chain if no part is trusted.
     */
    private fun validatePath(
        factory: CertificateFactory,
        certs: List<X509Certificate>,
        anchors: Set<TrustAnchor>,
        checkDate: Date?,
    ): Pair<List<X509Certificate>, PKIXCertPathValidatorResult> {
        val parameters = PKIXParameters(anchors)
        parameters.isRevocationEnabled = false
        if (checkDate != null) {
            parameters.date = checkDate
        }
        val validator = CertPathValidator.getInstance("PKIX")
        var first: CertPathValidatorException? = null
        for (length in certs.size downTo 1) {
            val path = certs.take(length)
            try {
                val result = validator.validate(factory.generateCertPath(path), parameters)
                return Pair(path, result as PKIXCertPathValidatorResult)
            } catch (error: CertPathValidatorException) {
                first = first ?: error
            }
        }
        throw checkNotNull(first)
    }

    private fun evaluateRevocation(
        factory: CertificateFactory,
        certs: List<X509Certificate>,
        anchors: Set<TrustAnchor>,
        policies: List<Triple<Int, String, Long>>,
        checkDate: Date?,
        ocspResponses: List<ByteArray>,
    ): Pair<Int, Boolean> {
        var requirePositive = false
        var crlOnly = false
        for ((kind, _, flags) in policies) {
            if (kind == POLICY_REVOCATION) {
                if ((flags and REVOCATION_REQUIRE_POSITIVE.toLong()) != 0L) {
                    requirePositive = true
                }
                if ((flags and REVOCATION_CRL_METHOD.toLong()) != 0L &&
                    (flags and REVOCATION_OCSP_METHOD.toLong()) == 0L
                ) {
                    crlOnly = true
                }
            }
        }
        var positiveOcsp = false
        if (ocspResponses.isNotEmpty() && anchors.isNotEmpty() && !crlOnly) {
            try {
                val validator = CertPathValidator.getInstance("PKIX")
                val checker = validator.revocationChecker as PKIXRevocationChecker
                checker.options =
                    EnumSet.of(
                        PKIXRevocationChecker.Option.NO_FALLBACK,
                        PKIXRevocationChecker.Option.ONLY_END_ENTITY,
                    )
                checker.ocspResponses = mapOf(certs.first() to ocspResponses.first())
                val parameters = PKIXParameters(anchors)
                parameters.isRevocationEnabled = false
                if (checkDate != null) {
                    parameters.date = checkDate
                }
                parameters.addCertPathChecker(checker)
                validator.validate(factory.generateCertPath(certs), parameters)
                positiveOcsp = true
            } catch (error: CertPathValidatorException) {
                if (error.reason == CertPathValidatorException.BasicReason.REVOKED) {
                    return Pair(FAILURE_REVOKED, true)
                }
            } catch (_: Throwable) {
                // Stapled OCSP could not verify positively.
            }
        }
        if (requirePositive && (crlOnly || !positiveOcsp)) {
            return Pair(FAILURE_REVOCATION_INCOMPLETE, false)
        }
        return Pair(0, false)
    }

    private fun buildTrustAnchors(
        factory: CertificateFactory,
        customAnchorsDer: List<ByteArray>?,
        anchorOnly: Boolean,
    ): Set<TrustAnchor> {
        val anchors = mutableSetOf<TrustAnchor>()
        val includeSystem = customAnchorsDer == null || !anchorOnly
        if (includeSystem) {
            val tmf = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
            tmf.init(null as KeyStore?)
            for (manager in tmf.trustManagers) {
                if (manager is X509TrustManager) {
                    for (issuer in manager.acceptedIssuers) {
                        anchors.add(TrustAnchor(issuer, null))
                    }
                }
            }
        }
        if (customAnchorsDer != null) {
            for (der in customAnchorsDer) {
                val cert = factory.generateCertificate(ByteArrayInputStream(der)) as X509Certificate
                anchors.add(TrustAnchor(cert, null))
            }
        }
        return anchors
    }

    private fun isWeakKey(cert: X509Certificate): Boolean =
        when (val key = cert.publicKey) {
            is RSAPublicKey -> key.modulus.bitLength() < MIN_RSA_BITS
            is ECPublicKey -> key.params.order.bitLength() < MIN_EC_BITS
            else -> false
        }

    private fun allowsPurpose(
        cert: X509Certificate,
        requiredOid: String,
    ): Boolean {
        val usages = cert.extendedKeyUsage ?: return true
        return usages.isEmpty() || requiredOid in usages
    }

    private fun matchesHostOrIp(
        cert: X509Certificate,
        expected: String,
    ): Boolean {
        val sans = cert.subjectAlternativeNames ?: return false
        val isIp = IosTlsCodec.isNumericIp(expected)
        val expectedAddress =
            if (isIp) {
                try {
                    InetAddress.getByName(expected).address
                } catch (_: Exception) {
                    null
                }
            } else {
                null
            }
        for (entry in sans) {
            if (entry.size < 2) continue
            val type = entry[0] as? Int ?: continue
            val value = entry[1] as? String ?: continue
            if (isIp && type == 7 && expectedAddress != null) {
                val candidate =
                    try {
                        InetAddress.getByName(value).address
                    } catch (_: Exception) {
                        null
                    }
                if (candidate != null && candidate.contentEquals(expectedAddress)) {
                    return true
                }
            } else if (!isIp && type == 2 && dnsNameMatches(value, expected)) {
                return true
            }
        }
        return false
    }

    private fun dnsNameMatches(
        pattern: String,
        host: String,
    ): Boolean {
        val normalizedPattern = pattern.trimEnd('.').lowercase()
        val normalizedHost = host.trimEnd('.').lowercase()
        if (normalizedPattern == normalizedHost) return true
        if (!normalizedPattern.startsWith("*.")) return false
        val suffix = normalizedPattern.substring(1)
        // "*.com" would stand for everybody's names.
        if (!suffix.drop(1).contains('.')) return false
        if (!normalizedHost.endsWith(suffix)) return false
        val prefix = normalizedHost.substring(0, normalizedHost.length - suffix.length)
        return prefix.isNotEmpty() && !prefix.contains('.')
    }

    private fun classifyPkixException(error: CertPathValidatorException): Pair<Int, Boolean> =
        when (error.reason) {
            CertPathValidatorException.BasicReason.EXPIRED,
            CertPathValidatorException.BasicReason.NOT_YET_VALID,
            -> {
                Pair(FAILURE_EXPIRED, false)
            }

            CertPathValidatorException.BasicReason.REVOKED -> {
                Pair(FAILURE_REVOKED, true)
            }

            CertPathValidatorException.BasicReason.ALGORITHM_CONSTRAINED -> {
                Pair(FAILURE_WEAK_KEY, false)
            }

            CertPathValidatorException.BasicReason.UNDETERMINED_REVOCATION_STATUS -> {
                Pair(FAILURE_REVOCATION_INCOMPLETE, false)
            }

            else -> {
                val cause = error.cause
                when (cause) {
                    is CertificateExpiredException,
                    is CertificateNotYetValidException,
                    -> Pair(FAILURE_EXPIRED, false)

                    else -> Pair(FAILURE_UNTRUSTED_ROOT, false)
                }
            }
        }

    private fun encodeOutcome(
        failures: Int,
        fatal: Boolean,
        chain: List<ByteArray>,
    ): ByteArray {
        val output = ByteArrayOutputStream()
        val writer = DataOutputStream(output)
        writer.writeInt(failures)
        writer.writeByte(if (fatal) 1 else 0)
        writer.writeInt(chain.size)
        for (cert in chain) {
            IosTlsCodec.writeChunk(writer, cert)
        }
        writer.flush()
        return output.toByteArray()
    }
}
