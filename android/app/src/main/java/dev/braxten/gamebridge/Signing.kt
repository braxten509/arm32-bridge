// The key that converted games and iPhone game apps are signed with, and the signing call.
// Used by Converter.kt and IphoneApps.kt. Uses Android's key store and the debug key in the app's assets.
// Main parts: key (picks the debug key or the phone's own), debugKey, phoneKey, and sign.

package dev.braxten.gamebridge

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import com.android.apksig.ApkSigner
import java.io.File
import java.io.FileNotFoundException
import java.math.BigInteger
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.cert.X509Certificate
import java.util.Date
import javax.security.auth.x500.X500Principal

/**
 * The key converted games are signed with. The owner's build carries the PC's debug key in its
 * assets (tools/build-app.sh), so PC and phone conversions replace each other. A public build
 * has none and makes its own key in Android's key store on first use; it never leaves the phone.
 */
object Signing {
    private const val ALIAS = "gamebridge-games"

    private class Key(
        val key: PrivateKey,
        val certificates: List<X509Certificate>,
    )

    private var cached: Key? = null

    @Synchronized
    private fun key(context: Context): Key = cached ?: (debugKey(context) ?: phoneKey()).also { cached = it }

    private fun debugKey(context: Context): Key? {
        val password = "android".toCharArray()
        val store = KeyStore.getInstance("PKCS12")
        try {
            context.assets.open("debug.keystore").use { store.load(it, password) }
        } catch (_: FileNotFoundException) {
            return null
        }
        return Key(
            store.getKey("androiddebugkey", password) as PrivateKey,
            store.getCertificateChain("androiddebugkey").map { it as X509Certificate },
        )
    }

    private fun phoneKey(): Key {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (!store.containsAlias(ALIAS)) {
            // APK signatures use RSA with PKCS#1 padding; SHA-1 is for the old-style (v1) signature
            // of games that still run on Android 4.2 and older.
            val spec =
                KeyGenParameterSpec
                    .Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                    .setKeySize(2048)
                    .setSignaturePaddings(KeyProperties.SIGNATURE_PADDING_RSA_PKCS1)
                    .setDigests(KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_SHA1)
                    .setCertificateSubject(X500Principal("CN=Game Bridge"))
                    .setCertificateSerialNumber(BigInteger.ONE)
                    .setCertificateNotBefore(Date(0))
                    // Android ignores a game's certificate dates, but far-off ones keep any checker quiet.
                    .setCertificateNotAfter(Date(4102444800000)) // 2100-01-01
                    .build()
            KeyPairGenerator
                .getInstance(KeyProperties.KEY_ALGORITHM_RSA, "AndroidKeyStore")
                .apply {
                    initialize(spec)
                }.generateKeyPair()
        }
        val entry = store.getEntry(ALIAS, null) as KeyStore.PrivateKeyEntry
        return Key(entry.privateKey, entry.certificateChain.map { it as X509Certificate })
    }

    /** SHA-256 digests of Game Bridge's existing game-signing certificate(s), without generating a new key. */
    @Synchronized
    fun existingCertificateDigests(context: Context): Set<String> {
        val existing = cached ?: debugKey(context) ?: existingPhoneKey() ?: return emptySet()
        return existing.certificates.mapTo(HashSet()) { certificate ->
            val digest = MessageDigest.getInstance("SHA-256")
            digest.update(certificate.encoded)
            OfflineVaultArchive.digestHex(digest)
        }
    }

    private fun existingPhoneKey(): Key? {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (!store.containsAlias(ALIAS)) return null
        val entry = store.getEntry(ALIAS, null) as? KeyStore.PrivateKeyEntry ?: return null
        return Key(entry.privateKey, entry.certificateChain.map { it as X509Certificate })
    }

    fun sign(
        context: Context,
        input: File,
        output: File,
    ) {
        val key = key(context)
        val signer = ApkSigner.SignerConfig.Builder("CERT", key.key, key.certificates).build()
        ApkSigner
            .Builder(listOf(signer))
            .setInputApk(input)
            .setOutputApk(output)
            .setV1SigningEnabled(true)
            .setV2SigningEnabled(true)
            .build()
            .sign()
    }
}
