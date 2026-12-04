package za.co.hbit.droiddeck.agent

import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.mutableStateOf
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * The link between this phone's agent and Toolify (Toolify docs/agent-phone.md). An administrator
 * shows a one-time QR code on Agent Pending Verification; scanning it asks to link, the
 * administrator approves, and the phone collects a key that works only on Toolify's capture
 * routes. The key is kept encrypted in the Android Keystore.
 */
object ToolifyLink {
    private val token = SecureString("droiddeck-agent-toolify", "toolify")
    private const val PREFS = "agent"
    private val main = Handler(Looper.getMainLooper())

    /** Who the phone acts as in Toolify, or null when not linked. */
    val linkedAs = mutableStateOf<String?>(null)
    /** What the linking is doing now, for the Agent screen; null when nothing is happening. */
    val progress = mutableStateOf<String?>(null)
    @Volatile private var linking = false

    fun load(ctx: Context) {
        val p = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        linkedAs.value = if (token.has(ctx)) p.getString("toolify_user", null) ?: "Toolify" else null
    }

    fun isLinked(ctx: Context) = token.has(ctx)
    fun server(ctx: Context): String? = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString("toolify_server", null)

    /** `droiddeck-agent:<server>#<token>` from the QR code, or null. HTTPS only, except this phone itself (adb reverse). */
    fun parse(qr: String): Pair<String, String>? {
        if (!qr.startsWith("droiddeck-agent:")) return null
        val rest = qr.removePrefix("droiddeck-agent:")
        val hash = rest.lastIndexOf('#').takeIf { it > 0 } ?: return null
        val server = rest.substring(0, hash).trimEnd('/')
        val t = rest.substring(hash + 1)
        if (!Regex("^[A-Za-z0-9_-]{32,128}$").matches(t)) return null
        val uri = Uri.parse(server)
        val local = uri.host == "127.0.0.1" || uri.host == "localhost"
        if (uri.scheme != "https" && !(uri.scheme == "http" && local)) return null
        if (uri.host.isNullOrBlank() || !uri.path.isNullOrEmpty()) return null
        return server to t
    }

    private fun ui(block: () -> Unit) { main.post(block) }

    /** Scanned a link QR code: ask to link, then wait for the administrator to approve it. */
    fun begin(ctx: Context, qr: String) {
        val parsed = parse(qr) ?: return ui { progress.value = "That is not a Toolify agent phone QR code." }
        if (linking) return
        linking = true
        val app = ctx.applicationContext
        ui { progress.value = "Asking Toolify to link this phone…" }
        Thread({
            try {
                val (server, linkToken) = parsed
                val name = "${Build.MANUFACTURER.replaceFirstChar { it.uppercase() }} ${Build.MODEL}"
                val (code, body) = http("POST", "$server/api/agent/phone/link", JSONObject().put("token", linkToken).put("deviceName", name).toString(), null)
                val req = runCatching { JSONObject(body) }.getOrNull()
                if (code != 201 || req == null) return@Thread ui { progress.value = req?.optString("error")?.ifBlank { null } ?: "Toolify refused the link ($code)." }
                val user = req.optString("user")
                ui { progress.value = "Waiting for an administrator to approve this phone in Toolify (acting as $user)…" }
                val poll = JSONObject().put("requestId", req.getString("requestId")).put("requestSecret", req.getString("requestSecret")).toString()
                val deadline = System.currentTimeMillis() + 10 * 60 * 1000
                while (System.currentTimeMillis() < deadline) {
                    Thread.sleep(2500)
                    val (pc, pb) = http("POST", "$server/api/agent/phone/link/status", poll, null)
                    val st = runCatching { JSONObject(pb) }.getOrNull() ?: continue
                    if (pc != 200) return@Thread ui { progress.value = st.optString("error", "Linking failed ($pc).") }
                    when (st.optString("status")) {
                        "COMPLETED" -> {
                            token.save(app, st.getString("token"))
                            app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
                                .putString("toolify_server", server).putString("toolify_user", st.optString("user", user)).apply()
                            return@Thread ui { linkedAs.value = st.optString("user", user); progress.value = null }
                        }
                        "REJECTED" -> return@Thread ui { progress.value = "The administrator rejected this phone." }
                        "REVOKED", "EXPIRED" -> return@Thread ui { progress.value = "The link expired. Show a new QR code in Toolify and scan again." }
                    }
                }
                ui { progress.value = "Nobody approved the phone in time. Show a new QR code in Toolify and scan again." }
            } catch (e: Exception) {
                ui { progress.value = "Could not reach Toolify: ${e.message ?: e.javaClass.simpleName}" }
            } finally {
                linking = false
            }
        }, "toolify-link").start()
    }

    /** Unlinks: revokes the key in Toolify (best effort) and forgets it here. */
    fun unlink(ctx: Context) {
        val app = ctx.applicationContext
        val server = server(app)
        val key = token.load(app)
        forget(app)
        if (server != null && key != null) Thread({ runCatching { http("DELETE", "$server/api/agent/phone", null, key) } }, "toolify-unlink").start()
    }

    private fun forget(ctx: Context) {
        token.clear(ctx)
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().remove("toolify_user").apply()
        ui { linkedAs.value = null }
    }

    /**
     * Calls a Toolify capture route as the linked phone. Only paths under /api/agent/ are allowed
     * (Toolify refuses the key everywhere else anyway). Returns the status and the response body.
     */
    fun call(ctx: Context, method: String, path: String, body: String?): Pair<Int, String> {
        if (!path.startsWith("/api/agent/") || path.contains("..") || path.contains("://")) throw AgentError("Only /api/agent/… paths are allowed.")
        val server = server(ctx) ?: throw AgentError("This phone is not linked to Toolify.")
        val key = token.load(ctx) ?: throw AgentError("This phone is not linked to Toolify.")
        val result = http(method, server + path, body, key)
        if (result.first == 401 && result.second.contains("AGENT_PHONE_UNLINKED")) {
            forget(ctx)
            throw AgentError("Toolify no longer accepts this phone (it was revoked or unused for 90 days). Link it again.")
        }
        return result
    }

    private fun http(method: String, url: String, body: String?, bearer: String?): Pair<Int, String> {
        val c = URL(url).openConnection() as HttpURLConnection
        try {
            c.requestMethod = method
            c.connectTimeout = 15_000
            c.readTimeout = 90_000
            c.setRequestProperty("Accept", "application/json")
            if (bearer != null) c.setRequestProperty("Authorization", "Bearer $bearer")
            if (body != null) {
                c.doOutput = true
                c.setRequestProperty("Content-Type", "application/json")
                c.outputStream.use { it.write(body.toByteArray()) }
            }
            val code = c.responseCode
            val text = (if (code >= 400) c.errorStream else c.inputStream)?.bufferedReader()?.use { it.readText() }.orEmpty()
            return code to text
        } finally {
            c.disconnect()
        }
    }
}
