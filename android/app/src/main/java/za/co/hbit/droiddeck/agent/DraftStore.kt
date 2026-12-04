package za.co.hbit.droiddeck.agent

import android.content.Context

/** The unsent text of the Agent screen's task box, kept until it is sent so it survives the app being killed. */
object DraftStore {
    private const val PREFS = "agent_draft"
    private const val KEY = "task"

    fun load(ctx: Context): String = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, "") ?: ""

    fun save(ctx: Context, text: String) {
        val p = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
        if (text.isEmpty()) p.remove(KEY) else p.putString(KEY, text)
        p.apply()
    }

    fun clear(ctx: Context) = save(ctx, "")
}
