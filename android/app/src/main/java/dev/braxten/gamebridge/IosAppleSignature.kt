// Whether Apple vouches for who signed a program: the signature's message, checked up to Apple's root certificate.
//
// Used by IosSignature.kt. Uses only java.security: the message's layout (CMS, in DER) is read here, and no
// cryptography is done by hand.
//
// Main parts: IosSigner, the checks in order, the certificates' chain, and reading the layout.

package dev.braxten.gamebridge

import java.math.BigInteger
import java.security.MessageDigest
import java.security.Signature
import java.security.cert.CertPathValidator
import java.security.cert.Certificate
import java.security.cert.CertificateFactory
import java.security.cert.PKIXCertPathChecker
import java.security.cert.PKIXParameters
import java.security.cert.TrustAnchor
import java.security.cert.X509Certificate
import javax.security.auth.x500.X500Principal

/** Who signed: the App Store (no [team]), or a developer's certificate of one team. */
internal class IosSigner(
    val team: String?,
)

internal object IosAppleSignature {
    /** SHA-256 of "Apple Root CA", the certificate an iPhone app's signature ends at. */
    private const val APPLE_ROOT = "b0b1730ecbc7ff4505142c49f1295e6eda6bcaed7e2c68c5be91b5a11001f024"
    private const val CODE_SIGNING = "1.3.6.1.5.5.7.3.3"

    /** Apple marks the certificate the App Store signs with, and its own marks begin alike. */
    private const val APP_STORE_MARK = "1.2.840.113635.100.6.1.3"
    private const val APPLE_MARKS = "1.2.840.113635."

    private const val MOST_CERTIFICATES = 5

    // The message's layout: the first length byte that leaves the length open, the tag bit of a value made of
    // values, and more nesting than any signature has.
    private const val OPEN_LENGTH = 0x80
    private const val MADE_OF_VALUES = 0x20
    private const val MOST_DEPTH = 24

    // Object identifiers as their bytes, in hex.
    private const val SIGNED_DATA = "2a864886f70d010702"
    private const val MESSAGE_DIGEST = "2a864886f70d010904"
    private val DIGESTS =
        mapOf(
            "2b0e03021a" to "SHA-1",
            "608648016503040201" to "SHA-256",
            "608648016503040202" to "SHA-384",
            "608648016503040203" to "SHA-512",
        )

    private const val SEQUENCE_OF_CERTIFICATES = 0xa0
    private const val SIGNED_ATTRIBUTES = 0xa0
    private const val SET: Byte = 0x31

    /** The team in a certificate's subject, not one a name with an escaped comma spells out. */
    private val UNIT = Regex("""(?:^|(?<!\\),)OU=([A-Z0-9]{10})(?=,|$)""")

    /** What the signature message holds that the checks need. */
    private class Message(
        val certificates: List<X509Certificate>,
        val signer: X509Certificate,
        val digest: String,
        /** The signed attributes as they were signed; null when the signature is of the content itself. */
        val attributes: ByteArray?,
        /** The content's digest as the attributes give it. */
        val stated: ByteArray?,
        val signature: ByteArray,
    )

    /** Who signed `signed` with the signature message `message`; null when that can't be proven. */
    fun signer(
        message: ByteArray,
        signed: ByteArray,
    ): IosSigner? = runCatching { checked(read(message), signed) }.getOrNull()

    private fun checked(
        message: Message,
        signed: ByteArray,
    ): IosSigner? {
        if (message.stated != null) {
            val digest = MessageDigest.getInstance(message.digest).digest(signed)
            if (!MessageDigest.isEqual(digest, message.stated)) return null
        }
        val leaf = message.signer
        val kind = if (leaf.publicKey.algorithm == "EC") "ECDSA" else "RSA"
        val check = Signature.getInstance(message.digest.replace("-", "") + "with" + kind)
        check.initVerify(leaf.publicKey)
        check.update(message.attributes ?: signed)
        if (!check.verify(message.signature) || !trusted(leaf, message.certificates)) return null
        if (leaf.getExtensionValue(APP_STORE_MARK) != null) return IosSigner(null)
        val team = UNIT.find(leaf.subjectX500Principal.getName(X500Principal.RFC2253)) ?: return null
        return IosSigner(team.groupValues[1])
    }

    /** Whether `leaf` may sign programs and Apple's root vouches for it through `others`; throws if not. */
    private fun trusted(
        leaf: X509Certificate,
        others: List<X509Certificate>,
    ): Boolean {
        if (leaf.basicConstraints != -1 || leaf.extendedKeyUsage?.contains(CODE_SIGNING) != true) return false
        val root = others.firstOrNull { hex(sha256(it.encoded)) == APPLE_ROOT } ?: return false
        val path = mutableListOf(leaf)
        while (path.last().issuerX500Principal != root.subjectX500Principal) {
            if (path.size >= MOST_CERTIFICATES) return false
            val issuer = path.last().issuerX500Principal
            path.add(others.firstOrNull { it.subjectX500Principal == issuer && it !in path } ?: return false)
        }
        val parameters = PKIXParameters(setOf(TrustAnchor(root, null)))
        parameters.isRevocationEnabled = false
        // The App Store's signature carries no time anyone vouches for: judged on the day its certificate was made.
        parameters.date = leaf.notBefore
        parameters.addCertPathChecker(AppleMarks())
        val chain = CertificateFactory.getInstance("X.509").generateCertPath(path)
        CertPathValidator.getInstance("PKIX").validate(chain, parameters)
        return true
    }

    /** Apple's own marks on a certificate may be critical ones; knowing them or not changes nothing here. */
    private class AppleMarks : PKIXCertPathChecker() {
        override fun init(forward: Boolean) = Unit

        override fun isForwardCheckingSupported() = false

        override fun getSupportedExtensions(): Set<String>? = null

        override fun check(
            certificate: Certificate,
            unresolved: MutableCollection<String>,
        ) {
            unresolved.removeAll { it.startsWith(APPLE_MARKS) }
        }
    }

    private fun sha256(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes)

    private fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it.toInt() and 0xff) }

    /** ContentInfo, SignedData and its first SignerInfo, as RFC 5652 lays them out. */
    private fun read(bytes: ByteArray): Message {
        val outer = Der(bytes, 0, bytes.size).parts()
        require(hex(outer[0].content()) == SIGNED_DATA)
        val fields = outer[1].parts()[0].parts()
        val factory = CertificateFactory.getInstance("X.509")
        val certificates =
            fields
                .first { it.tag == SEQUENCE_OF_CERTIFICATES }
                .parts()
                .map { factory.generateCertificate(it.whole().inputStream()) as X509Certificate }
        // version, signer, digest, signed attributes, signature algorithm, signature
        val info = fields.last().parts()[0].parts()
        val (issuer, serial) = info[1].parts()
        val named = X500Principal(issuer.whole())
        val number = BigInteger(serial.content())
        val signer = certificates.first { it.issuerX500Principal == named && it.serialNumber == number }
        val digest = requireNotNull(DIGESTS[hex(info[2].parts()[0].content())])
        if (info[3].tag != SIGNED_ATTRIBUTES) {
            return Message(certificates, signer, digest, null, null, info[4].content())
        }
        val stated =
            info[3]
                .parts()
                .map { it.parts() }
                .first { hex(it[0].content()) == MESSAGE_DIGEST }[1]
                .parts()[0]
                .content()
        // They are signed as a set, not with the tag they carry inside the message.
        val attributes = info[3].whole().also { it[0] = SET }
        return Message(certificates, signer, digest, attributes, stated, info[5].content())
    }

    /**
     * One value of the message's layout: its tag, and where it and its content lie.
     *
     * DER gives every length; older signatures also leave some open and end the content with two zero
     * bytes (BER).
     */
    private class Der(
        private val bytes: ByteArray,
        private val start: Int,
        private val limit: Int,
        private val depth: Int = 0,
    ) {
        val tag: Int
        private val from: Int
        private val contentEnd: Int
        private val end: Int

        init {
            require(depth < MOST_DEPTH && start >= 0 && start + 2 <= limit)
            tag = bytes[start].toInt() and 0xff
            var length = bytes[start + 1].toInt() and 0xff
            var at = start + 2
            val open = length == OPEN_LENGTH
            if (length > OPEN_LENGTH) {
                val count = length - OPEN_LENGTH
                require(count in 1..3 && at + count <= limit)
                length = 0
                repeat(count) { length = (length shl 8) or (bytes[at++].toInt() and 0xff) }
            }
            from = at
            if (open) {
                // Only a value made of further values may leave its length open.
                require(tag and MADE_OF_VALUES != 0)
                while (!ends(at)) at = Der(bytes, at, limit, depth + 1).end
                contentEnd = at
                end = at + 2
            } else {
                require(length <= limit - at)
                contentEnd = at + length
                end = contentEnd
            }
        }

        private fun ends(at: Int): Boolean {
            require(at + 2 <= limit)
            return bytes[at] == 0.toByte() && bytes[at + 1] == 0.toByte()
        }

        fun content() = bytes.copyOfRange(from, contentEnd)

        fun whole() = bytes.copyOfRange(start, end)

        fun parts(): List<Der> {
            val found = mutableListOf<Der>()
            var at = from
            while (at < contentEnd) {
                val part = Der(bytes, at, contentEnd, depth + 1)
                found.add(part)
                at = part.end
            }
            return found
        }
    }
}
