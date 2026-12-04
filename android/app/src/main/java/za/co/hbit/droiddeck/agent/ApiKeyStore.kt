package za.co.hbit.droiddeck.agent

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** A string encrypted with an Android Keystore key that never leaves the phone, kept in prefs "agent". */
class SecureString(private val alias: String, private val name: String) {
    private val prefs = "agent"

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(alias, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build()
        )
        return gen.generateKey()
    }

    fun save(ctx: Context, value: String) {
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val enc = c.doFinal(value.trim().toByteArray())
        ctx.getSharedPreferences(prefs, Context.MODE_PRIVATE).edit()
            .putString("${name}_iv", Base64.encodeToString(c.iv, Base64.NO_WRAP))
            .putString("${name}_data", Base64.encodeToString(enc, Base64.NO_WRAP))
            .apply()
    }

    fun load(ctx: Context): String? {
        val p = ctx.getSharedPreferences(prefs, Context.MODE_PRIVATE)
        val iv = p.getString("${name}_iv", null) ?: return null
        val data = p.getString("${name}_data", null) ?: return null
        return runCatching {
            val c = Cipher.getInstance("AES/GCM/NoPadding")
            c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, Base64.decode(iv, Base64.NO_WRAP)))
            String(c.doFinal(Base64.decode(data, Base64.NO_WRAP)))
        }.getOrNull()
    }

    fun has(ctx: Context) = ctx.getSharedPreferences(prefs, Context.MODE_PRIVATE).contains("${name}_data")

    fun clear(ctx: Context) = ctx.getSharedPreferences(prefs, Context.MODE_PRIVATE).edit().remove("${name}_iv").remove("${name}_data").apply()
}

/** The Claude API key. Same Keystore alias and prefs keys as before, so a saved key survives the update. */
object ApiKeyStore {
    private val store = SecureString("droiddeck-agent-apikey", "key")
    fun save(ctx: Context, apiKey: String) = store.save(ctx, apiKey)
    fun load(ctx: Context): String? = store.load(ctx)
    fun has(ctx: Context) = store.has(ctx)
    fun clear(ctx: Context) = store.clear(ctx)
}
