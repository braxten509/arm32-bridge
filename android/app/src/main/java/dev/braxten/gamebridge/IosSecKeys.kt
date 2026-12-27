// SecKey work for the iPhone layer, done by the phone's own cryptography.
//
// Used by IosGameActivity.keyCall, which the engine calls over JNI from
// ios/src/apple_system/key_engine/java.rs. Uses java.security and javax.crypto.
//
// A request is the operation's number and then each part behind its four-byte length. An answer is one
// byte saying whether it worked, then the result.
//
// Arrays that held keys or plain bytes are zeroed before `call` returns. The copies java.security and
// javax.crypto make for themselves cannot be reached.
//
// Main parts, in order: operation numbers, `call`, then RSA, elliptic curves, AES-GCM, new keys and HMAC.
package dev.braxten.gamebridge

import java.nio.ByteBuffer
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.PrivateKey
import java.security.PublicKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.security.spec.MGF1ParameterSpec
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.X509EncodedKeySpec
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.OAEPParameterSpec
import javax.crypto.spec.PSource
import javax.crypto.spec.SecretKeySpec

internal object IosSecKeys {
    private const val RSA_PUBLIC = 1
    private const val RSA_PRIVATE = 2
    private const val CURVE_SIGN = 3
    private const val CURVE_VERIFY = 4
    private const val SHARED_SECRET = 5
    private const val SEAL = 6
    private const val OPEN = 7
    private const val GENERATE_RSA = 8
    private const val GENERATE_CURVE = 9
    private const val HMAC_SHA256 = 10
    private const val TAG_BITS = 128

    fun call(request: ByteArray): ByteArray {
        val parts = mutableListOf<ByteArray>()
        return try {
            runCatching {
                val result = run(request, parts)
                try {
                    byteArrayOf(1) + result
                } finally {
                    result.fill(0)
                }
            }.getOrElse { byteArrayOf(0) }
        } finally {
            parts.forEach { it.fill(0) }
            request.fill(0)
        }
    }

    // Puts the request's parts into `parts`, so that the caller can zero them whatever happens.
    private fun run(
        request: ByteArray,
        parts: MutableList<ByteArray>,
    ): ByteArray {
        val input = ByteBuffer.wrap(request)
        val operation = input.get().toInt()
        while (input.hasRemaining()) {
            val length = input.int
            require(length >= 0 && length <= input.remaining())
            parts.add(ByteArray(length).also { input.get(it) })
        }
        return when (operation) {
            RSA_PUBLIC -> rsa(parts, Cipher.ENCRYPT_MODE)
            RSA_PRIVATE -> rsa(parts, Cipher.DECRYPT_MODE)
            CURVE_SIGN -> sign(parts[0], parts[1])
            CURVE_VERIFY -> verify(parts[0], parts[1], parts[2])
            SHARED_SECRET -> sharedSecret(parts[0], parts[1])
            SEAL -> galois(Cipher.ENCRYPT_MODE, parts)
            OPEN -> galois(Cipher.DECRYPT_MODE, parts)
            GENERATE_RSA -> generateRsa(ByteBuffer.wrap(parts[0]).int)
            GENERATE_CURVE -> generateCurve(String(parts[0], Charsets.US_ASCII))
            HMAC_SHA256 -> authenticate(parts[0], parts[1])
            else -> throw IllegalArgumentException("unknown key operation")
        }
    }

    private fun publicKey(
        algorithm: String,
        bytes: ByteArray,
    ): PublicKey = KeyFactory.getInstance(algorithm).generatePublic(X509EncodedKeySpec(bytes))

    private fun privateKey(
        algorithm: String,
        bytes: ByteArray,
    ): PrivateKey = KeyFactory.getInstance(algorithm).generatePrivate(PKCS8EncodedKeySpec(bytes))

    // Parts: padding name, its hash, the key, the block.
    private fun rsa(
        parts: List<ByteArray>,
        mode: Int,
    ): ByteArray {
        val padding = String(parts[0], Charsets.US_ASCII)
        val key =
            if (mode == Cipher.ENCRYPT_MODE) publicKey("RSA", parts[2]) else privateKey("RSA", parts[2])
        val cipher =
            when (padding) {
                // Only to encrypt: decrypting would throw for a wrong block, so the engine takes that
                // padding off itself (see rsa_rejection.rs).
                "pkcs1" -> {
                    require(mode == Cipher.ENCRYPT_MODE)
                    Cipher.getInstance("RSA/ECB/PKCS1Padding").apply { init(mode, key) }
                }

                "oaep" -> {
                    val hash = String(parts[1], Charsets.US_ASCII)
                    val settings =
                        OAEPParameterSpec(hash, "MGF1", MGF1ParameterSpec(hash), PSource.PSpecified.DEFAULT)
                    Cipher.getInstance("RSA/ECB/OAEPPadding").apply { init(mode, key, settings) }
                }

                else -> {
                    Cipher.getInstance("RSA/ECB/NoPadding").apply { init(mode, key) }
                }
            }
        return cipher.doFinal(parts[3])
    }

    private fun authenticate(
        key: ByteArray,
        data: ByteArray,
    ): ByteArray {
        val code = Mac.getInstance("HmacSHA256")
        code.init(SecretKeySpec(key, "HmacSHA256"))
        return code.doFinal(data)
    }

    private fun sign(
        key: ByteArray,
        digest: ByteArray,
    ): ByteArray {
        val signer = Signature.getInstance("NONEwithECDSA")
        signer.initSign(privateKey("EC", key))
        signer.update(digest)
        return signer.sign()
    }

    private fun verify(
        key: ByteArray,
        digest: ByteArray,
        signature: ByteArray,
    ): ByteArray {
        val checker = Signature.getInstance("NONEwithECDSA")
        checker.initVerify(publicKey("EC", key))
        checker.update(digest)
        return byteArrayOf(if (checker.verify(signature)) 1 else 0)
    }

    private fun sharedSecret(
        own: ByteArray,
        other: ByteArray,
    ): ByteArray {
        val agreement = KeyAgreement.getInstance("ECDH")
        agreement.init(privateKey("EC", own))
        agreement.doPhase(publicKey("EC", other), true)
        return agreement.generateSecret()
    }

    // Parts: key, nonce, associated bytes, input.
    private fun galois(
        mode: Int,
        parts: List<ByteArray>,
    ): ByteArray {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(mode, SecretKeySpec(parts[0], "AES"), GCMParameterSpec(TAG_BITS, parts[1]))
        if (parts[2].isNotEmpty()) cipher.updateAAD(parts[2])
        return cipher.doFinal(parts[3])
    }

    private fun generateRsa(bits: Int): ByteArray {
        val generator = KeyPairGenerator.getInstance("RSA")
        generator.initialize(bits)
        return generator.generateKeyPair().private.encoded
    }

    private fun generateCurve(name: String): ByteArray {
        val generator = KeyPairGenerator.getInstance("EC")
        generator.initialize(ECGenParameterSpec(name))
        return generator.generateKeyPair().private.encoded
    }
}
