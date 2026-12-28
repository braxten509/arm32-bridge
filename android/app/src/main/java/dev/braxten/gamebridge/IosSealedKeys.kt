// Locking a game's protected keychain bytes with keys of Android's Keystore that open only for their owner.
//
// Used by IosAuthentication.kt. The game's side is ios/src/apple/core_data/keychain_sealed.rs.
//
// Each game has one key pair for each way of checking. The public half locks without asking anyone; the
// private half stays in the Keystore and works once for each check of the prompt that carries its cipher.
// The bytes themselves are locked with an AES key of their own, which the pair wraps.
//
// Main parts: locking, the cipher a prompt unlocks, opening, and the keys.

package dev.braxten.gamebridge

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.PublicKey
import java.security.spec.MGF1ParameterSpec
import java.security.spec.X509EncodedKeySpec
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.OAEPParameterSpec
import javax.crypto.spec.PSource
import javax.crypto.spec.SecretKeySpec

private const val KEYSTORE = "AndroidKeyStore"
private const val WRAPPING = "RSA/ECB/OAEPWithSHA-256AndMGF1Padding"
private const val LOCKING = "AES/GCM/NoPadding"
private const val FORM: Byte = 1
private const val PAIR_BITS = 2048
private const val KEY_BITS = 256
private const val TAG_BITS = 128
private const val VECTOR_BYTES = 12

/** The form's number and the two bytes of the wrapped key's length. */
private const val HEAD_BYTES = 3

/** The Keystore's way of this wrapping: the mask is made with SHA-1. */
private val wrappingSpec =
    OAEPParameterSpec("SHA-256", "MGF1", MGF1ParameterSpec.SHA1, PSource.PSpecified.DEFAULT)

internal class IosSealedKeys(
    private val gameId: String,
) {
    /** The bytes locked for `method`; throws where the phone can't keep such a key. */
    fun seal(
        method: String,
        plain: ByteArray,
    ): ByteArray {
        val key = KeyGenerator.getInstance("AES").apply { init(KEY_BITS) }.generateKey()
        val locking = Cipher.getInstance(LOCKING).apply { init(Cipher.ENCRYPT_MODE, key) }
        val locked = locking.doFinal(plain)
        val wrapping = Cipher.getInstance(WRAPPING)
        wrapping.init(Cipher.ENCRYPT_MODE, publicKey(method), wrappingSpec)
        val raw = key.encoded
        val wrapped = wrapping.doFinal(raw)
        raw.fill(0)
        val head = byteArrayOf(FORM, (wrapped.size shr 8).toByte(), wrapped.size.toByte())
        return head + wrapped + locking.iv + locked
    }

    /** The cipher for the prompt to unlock; null when this method's key is not there or no longer good. */
    fun cipher(method: String): Cipher? {
        val key = keys().getKey(alias(method), null) as? PrivateKey ?: return null
        return decrypting(key)
    }

    /** Opens what `seal` made, with the cipher the owner has just unlocked. */
    fun open(
        cipher: Cipher,
        sealed: ByteArray,
    ): ByteArray {
        require(sealed.size > HEAD_BYTES && sealed[0] == FORM)
        val length = (sealed[1].toInt() and 0xff shl 8) or (sealed[2].toInt() and 0xff)
        val vector = HEAD_BYTES + length
        val body = vector + VECTOR_BYTES
        require(sealed.size >= body)
        val raw = cipher.doFinal(sealed, HEAD_BYTES, length)
        val opening = Cipher.getInstance(LOCKING)
        opening.init(
            Cipher.DECRYPT_MODE,
            SecretKeySpec(raw, "AES"),
            GCMParameterSpec(TAG_BITS, sealed, vector, VECTOR_BYTES),
        )
        raw.fill(0)
        return opening.doFinal(sealed, body, sealed.size - body)
    }

    private fun alias(method: String) = "ios-keychain/$gameId/$method"

    private fun keys(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    private fun decrypting(key: PrivateKey): Cipher? =
        try {
            Cipher.getInstance(WRAPPING).apply { init(Cipher.DECRYPT_MODE, key, wrappingSpec) }
        } catch (_: KeyPermanentlyInvalidatedException) {
            // Fingers were added, or the lock was taken off: what this key locked is gone for good.
            null
        }

    /** The public half, of a new pair when there is none that still works. */
    @Synchronized
    private fun publicKey(method: String): PublicKey {
        val store = keys()
        val alias = alias(method)
        val old = store.getKey(alias, null) as? PrivateKey
        if (old == null || decrypting(old) == null) {
            store.deleteEntry(alias)
            make(method)
        }
        // A copy outside the Keystore: locking with it needs no leave from anyone.
        val held = keys().getCertificate(alias).publicKey
        return KeyFactory.getInstance(held.algorithm).generatePublic(X509EncodedKeySpec(held.encoded))
    }

    private fun make(method: String) {
        val types =
            when (method) {
                "finger", "set" -> KeyProperties.AUTH_BIOMETRIC_STRONG
                "code" -> KeyProperties.AUTH_DEVICE_CREDENTIAL
                else -> KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL
            }
        val spec =
            KeyGenParameterSpec
                .Builder(alias(method), KeyProperties.PURPOSE_DECRYPT)
                .setKeySize(PAIR_BITS)
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_RSA_OAEP)
                .setUserAuthenticationRequired(true)
                .setUserAuthenticationParameters(0, types)
                .setInvalidatedByBiometricEnrollment(method == "set")
                .build()
        KeyPairGenerator
            .getInstance(KeyProperties.KEY_ALGORITHM_RSA, KEYSTORE)
            .apply { initialize(spec) }
            .generateKeyPair()
    }
}
