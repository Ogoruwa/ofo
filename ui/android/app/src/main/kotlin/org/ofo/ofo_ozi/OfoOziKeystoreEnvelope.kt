package org.ofo.ofo_ozi

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * General-purpose OS-native secret envelope backed by `AndroidKeyStore` (AES-256-GCM).
 *
 * Used for encrypting any local secret at rest (OTP secrets, future tokens, keys) — not
 * limited to OTPs. Ciphertext wire format:
 *   `version (1 byte = 0x01) || iv (12 bytes) || ciphertext || gcm_tag (16 bytes)`
 *
 * Zero new dependencies: uses `AndroidKeyStore` and `javax.crypto` from the Android SDK.
 */
object OfoOziKeystoreEnvelope {
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val KEY_ALIAS = "ofo_ozi_secret_envelope_v1"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val FORMAT_VERSION: Byte = 0x01
    private const val IV_LENGTH = 12
    private const val TAG_LENGTH_BITS = 128

    private external fun nativeRegisterEnvelope(): Boolean

    /** Loads `libofo_ffi.so` and registers this Keystore envelope with Rust before `startNode`. */
    fun initNative(): Boolean {
        return try {
            System.loadLibrary("ofo_ffi")
            nativeRegisterEnvelope()
        } catch (_: Throwable) {
            false
        }
    }

    @Synchronized
    private fun getOrCreateKey(): SecretKey {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) return existing

        val generator = KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES,
            ANDROID_KEYSTORE
        )
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .build()
        generator.init(spec)
        return generator.generateKey()
    }

    /** Encrypts [plaintext] under the `AndroidKeyStore` master key and returns versioned bytes. */
    fun wrap(plaintext: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        require(iv.size == IV_LENGTH) { "Unexpected GCM IV length: ${iv.size}" }
        val ciphertext = cipher.doFinal(plaintext)

        val out = ByteArray(1 + IV_LENGTH + ciphertext.size)
        out[0] = FORMAT_VERSION
        System.arraycopy(iv, 0, out, 1, IV_LENGTH)
        System.arraycopy(ciphertext, 0, out, 1 + IV_LENGTH, ciphertext.size)
        return out
    }

    /** Decrypts a versioned envelope produced by [wrap]. Throws on tampering or bad format. */
    fun unwrap(envelope: ByteArray): ByteArray {
        require(envelope.size > 1 + IV_LENGTH + (TAG_LENGTH_BITS / 8)) {
            "Envelope is truncated."
        }
        require(envelope[0] == FORMAT_VERSION) {
            "Unsupported envelope format version: ${envelope[0]}"
        }
        val iv = envelope.copyOfRange(1, 1 + IV_LENGTH)
        val ciphertext = envelope.copyOfRange(1 + IV_LENGTH, envelope.size)

        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(TAG_LENGTH_BITS, iv))
        return cipher.doFinal(ciphertext)
    }

    /** Deletes the envelope key from `AndroidKeyStore` (irreversibly invalidating wrapped data). */
    @Synchronized
    fun deleteKey(): Boolean {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        if (!keyStore.containsAlias(KEY_ALIAS)) return false
        keyStore.deleteEntry(KEY_ALIAS)
        return true
    }
}
