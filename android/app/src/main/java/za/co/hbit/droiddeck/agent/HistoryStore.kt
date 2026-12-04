package za.co.hbit.droiddeck.agent

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * The Agent screen's conversation, saved to the app's private files after every change so it is
 * still there after the app or phone restarts, until the owner chooses "Clear conversation".
 */
object HistoryStore {
    private const val FILE = "agent_history.json"
    /** Newest entries kept; long runs add a step entry per action. */
    private const val MAX_ENTRIES = 2000

    private fun file(ctx: Context) = File(ctx.applicationContext.filesDir, FILE)

    fun load(ctx: Context): List<AgentRunner.Entry> = try {
        val f = file(ctx)
        if (!f.exists()) emptyList() else {
            val a = JSONArray(f.readText())
            (0 until a.length()).map { i -> a.getJSONObject(i).let { AgentRunner.Entry(it.getString("k"), it.getString("t")) } }
        }
    } catch (_: Exception) { emptyList() }

    fun save(ctx: Context, entries: List<AgentRunner.Entry>) {
        try {
            val f = file(ctx)
            if (entries.isEmpty()) { f.delete(); return }
            val a = JSONArray()
            entries.takeLast(MAX_ENTRIES).forEach { a.put(JSONObject().put("k", it.kind).put("t", it.text)) }
            val tmp = File(f.parentFile, "$FILE.tmp")
            tmp.writeText(a.toString())
            tmp.renameTo(f)
        } catch (_: Exception) { }
    }
}
