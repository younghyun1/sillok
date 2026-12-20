package dev.cyh.sillok

import android.content.Context
import android.content.pm.PackageManager
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.util.AtomicFile
import java.io.File
import java.io.FileNotFoundException
import java.security.KeyStore
import java.security.ProviderException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Only a second, independent wrapping key crosses the bridge. App data is credential-encrypted. */
internal class DeviceKey(
    private val context: Context,
    directory: File = context.noBackupFilesDir,
    private val alias: String = "dev.cyh.sillok.background.v1"
) {
    private val file = AtomicFile(directory.resolve("unlock.v1"))

    private fun store() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    private fun generate(strong: Boolean): SecretKey {
        val spec = KeyGenParameterSpec.Builder(
            alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        ).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .setIsStrongBoxBacked(strong)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            .apply { init(spec) }.generateKey()
    }

    private fun newKey(): SecretKey {
        if (context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)) {
            try {
                return generate(true)
            } catch (_: StrongBoxUnavailableException) {
                // The secure element may not support AES-GCM. Still require Android Keystore.
            } catch (error: ProviderException) {
                if (error.cause !is StrongBoxUnavailableException) throw error
            }
        }
        return generate(false)
    }

    fun save(bytes: ByteArray) {
        // Check the key before replacing the enrolled device's Keystore entry.
        require(bytes.size == 32) { "Invalid device key length" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, newKey())
        cipher.updateAAD(alias.toByteArray())
        val data = cipher.iv + cipher.doFinal(bytes)
        val output = file.startWrite()
        try {
            output.write(data)
            file.finishWrite(output)
        } catch (error: Exception) {
            file.failWrite(output)
            throw error
        }
    }

    fun read(): ByteArray? {
        // A 12-byte IV, 32-byte device key and 16-byte tag. Probe one extra byte
        // to reject oversized or changing files without an unbounded allocation.
        val data = try {
            file.openRead().use { it.readNBytes(61) }
        } catch (_: FileNotFoundException) {
            return null
        }
        if (data.size != 60) return null
        val key = store().getKey(alias, null) as? SecretKey ?: return null
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, data, 0, 12))
        cipher.updateAAD(alias.toByteArray())
        return cipher.doFinal(data, 12, data.size - 12)
    }

    fun erase() {
        file.delete()
        store().deleteEntry(alias)
    }
}
