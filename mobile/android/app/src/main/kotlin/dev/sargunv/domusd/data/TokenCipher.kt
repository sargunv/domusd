package dev.sargunv.domusd.data

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Encrypts secrets with an AES-256-GCM key that never leaves the Android Keystore. The output is
 * `base64(iv || ciphertext)`. Keystore calls block, so call it off the main thread.
 */
class TokenCipher(private val keyAlias: String = "domusd_credentials") {
  fun encrypt(plaintext: String): String {
    val cipher = Cipher.getInstance(TRANSFORMATION)
    cipher.init(Cipher.ENCRYPT_MODE, key())
    val ciphertext = cipher.doFinal(plaintext.encodeToByteArray())
    return Base64.encodeToString(cipher.iv + ciphertext, Base64.NO_WRAP)
  }

  /** Returns null when the value can't be decrypted, e.g. after the key was wiped. */
  fun decrypt(encoded: String): String? = runCatching {
    val bytes = Base64.decode(encoded, Base64.NO_WRAP)
    val cipher = Cipher.getInstance(TRANSFORMATION)
    cipher.init(
      Cipher.DECRYPT_MODE,
      key(),
      GCMParameterSpec(TAG_BITS, bytes, 0, IV_BYTES),
    )
    cipher.doFinal(bytes, IV_BYTES, bytes.size - IV_BYTES).decodeToString()
  }
    .getOrNull()

  /** Synchronized so two first uses can't each generate (and overwrite) the key. */
  private fun key(): SecretKey =
    synchronized(lock) {
      val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
      (keyStore.getEntry(keyAlias, null) as? KeyStore.SecretKeyEntry)?.let {
        return@synchronized it.secretKey
      }
      val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
      generator.init(
        KeyGenParameterSpec.Builder(
            keyAlias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
          )
          .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
          .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
          .setKeySize(256)
          .build(),
      )
      generator.generateKey()
    }

  private companion object {
    val lock = Any()
    const val ANDROID_KEYSTORE = "AndroidKeyStore"
    const val TRANSFORMATION = "AES/GCM/NoPadding"
    const val IV_BYTES = 12
    const val TAG_BITS = 128
  }
}
