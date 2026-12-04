package za.co.hbit.droiddeck.link

import android.content.Context
import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject
import java.io.DataInputStream
import java.io.DataOutputStream
import java.util.UUID
import za.co.hbit.droiddeck.link.proto.Envelope

data class Desktop(val id: String, val name: String, val fingerprint: String, val pairedAt: Long)

/** Small persistent store: this phone's id and the trusted (paired) desktops. */
class Store(ctx: Context) {
    private val prefs: SharedPreferences = ctx.getSharedPreferences("droiddeck", Context.MODE_PRIVATE)

    /** Made once. Synchronised and written with commit(), so two first-run
     *  callers can't end up with two ids (A23). */
    val deviceId: String
        @Synchronized get() = prefs.getString("device_id", null) ?: ("ph-" + UUID.randomUUID().toString().replace("-", "").take(12)).also {
            prefs.edit().putString("device_id", it).commit()
        }

    /** SHA-256 of the link certificate, stored when the key is first seen (A1). */
    var keyFingerprint: String?
        get() = prefs.getString("key_fp", null)
        set(v) { prefs.edit().putString("key_fp", v).commit() }

    /** The link key turned out different from the stored one: Home warns until
     *  the user dismisses it (A1). */
    var keyChanged: Boolean
        get() = prefs.getBoolean("key_changed", false)
        set(v) { prefs.edit().putBoolean("key_changed", v).apply() }

    fun desktops(): List<Desktop> {
        val arr = JSONArray(prefs.getString("desktops", "[]"))
        return (0 until arr.length()).map {
            val o = arr.getJSONObject(it)
            Desktop(o.getString("id"), o.getString("name"), o.getString("fp"), o.optLong("at"))
        }
    }

    @Synchronized
    fun addDesktop(d: Desktop) {
        val list = desktops().filter { it.id != d.id && it.fingerprint != d.fingerprint } + d
        save(list)
    }

    @Synchronized
    fun removeDesktop(id: String) = save(desktops().filter { it.id != id })

    fun isTrusted(fp: String) = desktops().any { it.fingerprint.equals(fp, ignoreCase = true) }

    fun nameFor(fp: String) = desktops().firstOrNull { it.fingerprint.equals(fp, ignoreCase = true) }?.name ?: "desktop"

    private fun save(list: List<Desktop>) {
        val arr = JSONArray()
        list.forEach { arr.put(JSONObject().put("id", it.id).put("name", it.name).put("fp", it.fingerprint).put("at", it.pairedAt)) }
        prefs.edit().putString("desktops", arr.toString()).apply()
    }
}

/** Frame = 4-byte big-endian length + serialized Envelope (see proto/droiddeck.proto). */
object Frames {
    const val MAX = 64 * 1024 * 1024

    fun read(input: DataInputStream): Envelope {
        val len = input.readInt()
        if (len < 0 || len > MAX) throw java.io.IOException("bad frame length $len")
        val b = ByteArray(len)
        input.readFully(b)
        return Envelope.parseFrom(b)
    }

    fun write(out: DataOutputStream, env: Envelope) {
        val b = env.toByteArray()
        out.writeInt(b.size)
        out.write(b)
        out.flush()
    }
}
