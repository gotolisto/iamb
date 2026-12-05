package com.gotolisto.iamb.sync

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.iamb_sync_ffi.TokenVault

/**
 * The account's tokens, encrypted with an AES-GCM key that Android Keystore keeps and never hands out (ADR-0036
 * point 8), in the sync process's no-backup files: the 12-byte nonce, then the ciphertext and its tag. The tokens
 * arrive as one string the vault never reads. A file that no longer decrypts (the key is gone after a restore
 * to another phone) reads as no tokens: the person signs in again.
 */
class KeystoreVault(context: Context) : TokenVault {

    private val file = File(File(context.noBackupFilesDir, "sync"), "tokens.bin")

    private fun key(): SecretKey {
        val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    override fun load(): String? {
        if (!file.exists()) return null
        return try {
            val bytes = file.readBytes()
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, bytes, 0, NONCE))
            String(cipher.doFinal(bytes, NONCE, bytes.size - NONCE), Charsets.UTF_8)
        } catch (t: Exception) {
            Log.w(LOG, "the saved sign-in could not be read: ${t.javaClass.simpleName}")
            null
        }
    }

    override fun save(secret: String): Boolean = try {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val sealed = cipher.iv + cipher.doFinal(secret.toByteArray(Charsets.UTF_8))
        file.parentFile?.mkdirs()
        val tmp = File(file.path + ".tmp")
        tmp.writeBytes(sealed)
        tmp.renameTo(file)
    } catch (t: Exception) {
        Log.w(LOG, "the sign-in could not be saved: ${t.javaClass.simpleName}")
        false
    }

    override fun clear(): Boolean = !file.exists() || file.delete()

    private companion object {
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "iamb-sync-tokens"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val NONCE = 12
        const val TAG_BITS = 128
        const val LOG = "IambVault"
    }
}
