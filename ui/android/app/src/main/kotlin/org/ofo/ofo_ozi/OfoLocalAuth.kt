package org.ofo.ofo_ozi

import android.app.Activity
import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.annotation.SuppressLint
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import java.security.UnrecoverableKeyException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Native OS-auth boundary for Ofo local unlock.
 *
 * `prepareChallenge` wraps the Rust-rotated one-time challenge with a hardware-backed
 * Android Keystore AES-256-GCM key. `unlock` requires a fresh `BiometricPrompt` with the
 * decrypt `CryptoObject`; only on success does it unwrap the challenge and pass the raw
 * proof bytes directly to Rust (`nativeCompleteLocalUnlock`), never returning them to Dart.
 * Both JVM and Rust buffers are wiped immediately after verification.
 */
object OfoLocalAuth {
    private const val PREFS = "ofo_local_auth"
    private const val KEY_ALIAS = "ofo.local_unlock.wrap.v2"
    private const val PREF_IV = "iv"
    private const val PREF_CIPHERTEXT = "ciphertext"

    @JvmStatic
    external fun nativeCompleteLocalUnlock(tokenHex: ByteArray): Boolean

    init {
        try {
            System.loadLibrary("ofo_ffi")
        } catch (_: Throwable) {
            // The Flutter engine may load libofo_ffi.so itself; failure is handled as
            // UnsatisfiedLinkError at native call time (fail closed).
        }
    }

    /**
     * Wraps the one-time unlock challenge without prompting. Returns false on any failure.
     *
     * If biometric enrollment invalidated the Keystore key (`KeyPermanentlyInvalidatedException`),
     * the stale alias and wrapped challenge are discarded, a fresh key is generated, and the
     * fresh ephemeral challenge is wrapped once more. Rust rotates the challenge per attempt, so
     * deleting the old wrapped value cannot lock the user out.
     */
    fun prepareChallenge(context: Context, challengeHex: String): Boolean {
        if (challengeHex.isEmpty() || challengeHex.length > 128) {
            return false
        }
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return try {
            wrapChallenge(prefs, challengeHex, allowReset = true)
        } catch (_: Throwable) {
            false
        }
    }

    private fun wrapChallenge(
        prefs: SharedPreferences,
        challengeHex: String,
        allowReset: Boolean
    ): Boolean {
        return try {
            val key = getOrCreateKey()
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key)
            val plaintext = challengeHex.toByteArray(Charsets.UTF_8)
            val ciphertext = cipher.doFinal(plaintext)
            plaintext.fill(0)
            val ok = prefs.edit()
                .putString(PREF_IV, Base64.encodeToString(cipher.iv, Base64.NO_WRAP))
                .putString(PREF_CIPHERTEXT, Base64.encodeToString(ciphertext, Base64.NO_WRAP))
                .commit()
            ciphertext.fill(0)
            ok
        } catch (e: KeyPermanentlyInvalidatedException) {
            if (!allowReset) throw e
            resetKeyMaterial(prefs)
            wrapChallenge(prefs, challengeHex, allowReset = false)
        } catch (e: UnrecoverableKeyException) {
            if (!allowReset) throw e
            resetKeyMaterial(prefs)
            wrapChallenge(prefs, challengeHex, allowReset = false)
        }
    }

    /** Prompts with BiometricPrompt.CryptoObject and hands the unwrapped proof directly to Rust. */
    @SuppressLint("NewApi")
    fun unlock(activity: Activity, callback: (Boolean) -> Unit) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            callback(false)
            return
        }
        val prefs = activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val ivB64 = prefs.getString(PREF_IV, null)
        val ctB64 = prefs.getString(PREF_CIPHERTEXT, null)
        if (ivB64 == null || ctB64 == null) {
            callback(false)
            return
        }
        val iv: ByteArray
        val ciphertext: ByteArray
        val cipher: Cipher
        try {
            val key = getOrCreateKey()
            iv = Base64.decode(ivB64, Base64.NO_WRAP)
            ciphertext = Base64.decode(ctB64, Base64.NO_WRAP)
            cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv))
        } catch (e: KeyPermanentlyInvalidatedException) {
            // Biometric enrollment changed: the old key cannot decrypt the stale wrapped challenge.
            // Delete/regenerate, then return false so the caller requests a fresh Rust challenge
            // and prompts again instead of being permanently locked out.
            resetKeyMaterial(prefs)
            try {
                getOrCreateKey()
            } catch (_: Throwable) {
            }
            callback(false)
            return
        } catch (e: UnrecoverableKeyException) {
            resetKeyMaterial(prefs)
            try {
                getOrCreateKey()
            } catch (_: Throwable) {
            }
            callback(false)
            return
        } catch (_: Throwable) {
            callback(false)
            return
        }

        val executor = activity.mainExecutor
        val promptBuilder = BiometricPrompt.Builder(activity)
            .setTitle("Unlock Ọfọ")
            .setSubtitle("Confirm your identity to approve this action.")
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            promptBuilder.setAllowedAuthenticators(
                BiometricManager.Authenticators.BIOMETRIC_STRONG or
                    BiometricManager.Authenticators.DEVICE_CREDENTIAL
            )
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            @Suppress("DEPRECATION")
            promptBuilder.setDeviceCredentialAllowed(true)
        } else {
            promptBuilder.setNegativeButton("Cancel", executor) { _, _ ->
                ciphertext.fill(0)
                callback(false)
            }
        }
        val prompt = promptBuilder.build()

        activity.runOnUiThread {
            prompt.authenticate(
                BiometricPrompt.CryptoObject(cipher),
                CancellationSignal(),
                executor,
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(
                        result: BiometricPrompt.AuthenticationResult
                    ) {
                        var plaintext: ByteArray? = null
                        try {
                            val unlockedCipher = result.cryptoObject?.cipher ?: cipher
                            plaintext = unlockedCipher.doFinal(ciphertext)
                            val verified = nativeCompleteLocalUnlock(plaintext ?: ByteArray(0))
                            plaintext?.fill(0)
                            plaintext = null
                            ciphertext.fill(0)
                            prefs.edit()
                                .remove(PREF_IV)
                                .remove(PREF_CIPHERTEXT)
                                .apply()
                            callback(verified)
                        } catch (_: Throwable) {
                            plaintext?.fill(0)
                            ciphertext.fill(0)
                            callback(false)
                        }
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence?) {
                        ciphertext.fill(0)
                        callback(false)
                    }

                    override fun onAuthenticationFailed() {
                        // Allow retry within the same BiometricPrompt session.
                    }
                }
            )
        }
    }

    private fun resetKeyMaterial(prefs: SharedPreferences) {
        try {
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            if (ks.containsAlias(KEY_ALIAS)) {
                ks.deleteEntry(KEY_ALIAS)
            }
        } catch (_: Throwable) {
        }
        prefs.edit()
            .remove(PREF_IV)
            .remove(PREF_CIPHERTEXT)
            .apply()
    }

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(false)
            .build()
        gen.init(spec)
        return gen.generateKey()
    }
}
