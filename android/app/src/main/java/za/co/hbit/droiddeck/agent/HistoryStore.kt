package za.co.hbit.droiddeck.agent

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors

/**
 * The Agent screen's conversation, saved to the app's private files after every change so it is
 * still there after the app or phone restarts, until the owner chooses "Clear conversation".
 */
object HistoryStore {
    private const val FILE = "agent_history.json"
    /** Newest entries kept; long runs add a step entry per action. */
    private const val MAX_ENTRIES = 10_000
    /** Writes happen one at a time, in order, off the main thread (the file can be a few MB). */
    private val writer = Executors.newSingleThreadExecutor { r -> Thread(r, "droiddeck-agent-history") }

    private fun file(ctx: Context) = File(ctx.applicationContext.filesDir, FILE)

    fun load(ctx: Context): List<AgentRunner.Entry> = try {
        val f = file(ctx)
        if (!f.exists()) emptyList() else {
            val a = JSONArray(f.readText())
            (0 until a.length()).map { i -> a.getJSONObject(i).let { AgentRunner.Entry(it.getString("k"), it.getString("t")) } }
        }
    } catch (_: Exception) { emptyList() }

    /** Saves a snapshot of [entries] in the background. */
    fun save(ctx: Context, entries: List<AgentRunner.Entry>) {
        val f = file(ctx)
        val snapshot = entries.takeLast(MAX_ENTRIES)
        writer.execute { write(f, snapshot) }
    }

    private fun write(f: File, entries: List<AgentRunner.Entry>) {
        try {
            if (entries.isEmpty()) { f.delete(); return }
            val a = JSONArray()
            entries.forEach { a.put(JSONObject().put("k", it.kind).put("t", it.text)) }
            val tmp = File(f.parentFile, "$FILE.tmp")
            tmp.writeText(a.toString())
            tmp.renameTo(f)
        } catch (_: Exception) { }
    }
}
