// Checking the phone's owner for an iPhone game: Android's BiometricPrompt behind LAContext and the keychain.
//
// Used by IosPhoneServices.kt, as the phone service "authentication". The game's side is
// ios/src/apple/shared/user_check.rs; IosSealedKeys.kt keeps the keys that lock the keychain's protected bytes.
//
// Main parts: what the phone can check, the kind of sensor it has, locking bytes, and the prompt with its end.

package dev.braxten.gamebridge

import android.app.KeyguardManager
import android.content.DialogInterface
import android.content.pm.PackageManager
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.CancellationSignal

/** `LAPolicyDeviceOwnerAuthentication`: finger, face or the phone's lock. */
private const val DEVICE_OWNER = "2"

// The ways of checking, as ios/src/apple/shared/user_check.rs names them.
private const val ANY = "any"
private const val CODE = "code"

// `LAError` codes.
private const val FAILED = -1
private const val USER_CANCEL = -2
private const val USER_FALLBACK = -3
private const val SYSTEM_CANCEL = -4
private const val PASSCODE_NOT_SET = -5
private const val BIOMETRY_NOT_AVAILABLE = -6
private const val BIOMETRY_NOT_ENROLLED = -7
private const val BIOMETRY_LOCKOUT = -8

internal class IosAuthentication(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "authentication"

    private val activity get() = screen.activity

    private val sealed = IosSealedKeys(screen.gameId)

    /** The prompts that are up, by the game's number. */
    private val prompts = mutableMapOf<String, CancellationSignal>()

    override fun now(
        command: String,
        words: List<String>,
    ): String? =
        when (command) {
            "can" -> standing(words.firstOrNull() == DEVICE_OWNER).toString()
            "type" -> kind().toString()
            else -> null
        }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        when (command) {
            "ask" -> ask(request, words, bytes)
            "seal" -> seal(request, words.firstOrNull().orEmpty(), bytes ?: ByteArray(0))
            "cancel" -> prompts.remove(words.firstOrNull())?.cancel()
        }
    }

    override fun detachForRebuild() {
        prompts.values.toList().forEach(CancellationSignal::cancel)
        prompts.clear()
    }

    override fun stop() {
        prompts.values.toList().forEach(CancellationSignal::cancel)
        prompts.clear()
    }

    private fun authenticators(
        withLock: Boolean,
        biometric: Int = BiometricManager.Authenticators.BIOMETRIC_WEAK,
    ): Int = if (withLock) biometric or BiometricManager.Authenticators.DEVICE_CREDENTIAL else biometric

    /** Making a key can take a moment, so not on the screen's thread. */
    private fun seal(
        request: Long,
        method: String,
        plain: ByteArray,
    ) {
        Thread {
            val locked = runCatching { sealed.seal(method, plain) }.getOrNull()
            plain.fill(0)
            screen.news(name, request, if (locked == null) "error" else "ok", bytes = locked)
        }.start()
    }

    /** 0 when the phone can check now, else the `LAError` code. */
    private fun standing(withLock: Boolean): Int {
        val secure = activity.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true
        if (!secure) return PASSCODE_NOT_SET
        val manager = activity.getSystemService(BiometricManager::class.java) ?: return BIOMETRY_NOT_AVAILABLE
        return when (manager.canAuthenticate(authenticators(withLock))) {
            BiometricManager.BIOMETRIC_SUCCESS -> 0
            BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> BIOMETRY_NOT_ENROLLED
            else -> BIOMETRY_NOT_AVAILABLE
        }
    }

    /** `LABiometryType`: a phone with both a finger reader and face unlock counts as one with the reader. */
    private fun kind(): Int {
        val manager = activity.packageManager
        return when {
            manager.hasSystemFeature(PackageManager.FEATURE_FINGERPRINT) -> 1
            manager.hasSystemFeature(PackageManager.FEATURE_FACE) -> 2
            else -> 0
        }
    }

    /** Puts up the prompt for one way of checking; with `locked` bytes it opens them on success. */
    private fun ask(
        request: Long,
        words: List<String>,
        locked: ByteArray?,
    ) {
        val word = { place: Int -> words.getOrElse(place) { "" } }
        val method = word(0)
        val withLock = method == ANY || method == CODE
        val reason = word(1)
        val fallback = word(2)
        val number = word(4)
        val cipher = locked?.let { runCatching { sealed.cipher(method) }.getOrNull() }
        if (locked != null && cipher == null) return end(number, request, FAILED)
        val strength =
            if (locked == null) {
                BiometricManager.Authenticators.BIOMETRIC_WEAK
            } else {
                BiometricManager.Authenticators.BIOMETRIC_STRONG
            }
        val allowed =
            if (method == CODE) {
                BiometricManager.Authenticators.DEVICE_CREDENTIAL
            } else {
                authenticators(withLock, strength)
            }
        val builder =
            BiometricPrompt
                .Builder(activity)
                .setTitle(word(5).ifEmpty { "Confirm it is you" })
                .setAllowedAuthenticators(allowed)
        if (reason.isNotEmpty()) builder.setSubtitle(reason)
        // With the phone's lock as a way in, Android shows that instead of a button of ours.
        if (!withLock) {
            val label = fallback.ifEmpty { word(3).ifEmpty { "Cancel" } }
            val code = if (fallback.isEmpty()) USER_CANCEL else USER_FALLBACK
            builder.setNegativeButton(
                label,
                activity.mainExecutor,
                DialogInterface.OnClickListener { _, _ -> end(number, request, code) },
            )
        }
        val signal = CancellationSignal()
        prompts[number] = signal
        val answer =
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    prompts.remove(number)
                    if (locked == null) return screen.news(name, request, "ok")
                    val opened =
                        runCatching { sealed.open(checkNotNull(result.cryptoObject?.cipher), locked) }.getOrNull()
                    if (opened == null) return end(number, request, FAILED)
                    screen.news(name, request, "ok", bytes = opened)
                    opened.fill(0)
                }

                override fun onAuthenticationError(
                    errorCode: Int,
                    errorText: CharSequence,
                ) = end(number, request, codeFor(errorCode))
            }
        // A method the phone can't put up, such as fingers with none enrolled, comes back as an error.
        runCatching {
            val prompt = builder.build()
            if (cipher == null) {
                prompt.authenticate(signal, activity.mainExecutor, answer)
            } else {
                prompt.authenticate(BiometricPrompt.CryptoObject(cipher), signal, activity.mainExecutor, answer)
            }
        }.onFailure { end(number, request, FAILED) }
    }

    private fun end(
        number: String,
        request: Long,
        code: Int,
    ) {
        prompts.remove(number)
        screen.news(name, request, "error", listOf(code.toString()))
    }

    private fun codeFor(error: Int): Int =
        when (error) {
            BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED -> {
                USER_CANCEL
            }

            BiometricPrompt.BIOMETRIC_ERROR_CANCELED, BiometricPrompt.BIOMETRIC_ERROR_TIMEOUT -> {
                SYSTEM_CANCEL
            }

            BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT, BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT_PERMANENT -> {
                BIOMETRY_LOCKOUT
            }

            BiometricPrompt.BIOMETRIC_ERROR_NO_BIOMETRICS -> {
                BIOMETRY_NOT_ENROLLED
            }

            BiometricPrompt.BIOMETRIC_ERROR_HW_NOT_PRESENT -> {
                BIOMETRY_NOT_AVAILABLE
            }

            BiometricPrompt.BIOMETRIC_ERROR_NO_DEVICE_CREDENTIAL -> {
                PASSCODE_NOT_SET
            }

            else -> {
                FAILED
            }
        }
}
