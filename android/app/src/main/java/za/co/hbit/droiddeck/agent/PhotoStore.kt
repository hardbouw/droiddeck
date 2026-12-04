package za.co.hbit.droiddeck.agent

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Bundle
import android.util.Base64
import java.io.File

/**
 * Photos the agent keeps for Toolify. `keep_photo` stores the image here and gives Claude a short
 * handle ("photo-3"); `toolify_post` swaps the handle for the image just before sending, so photo
 * bytes never go through Claude.
 *
 * A normal WhatsApp photo (already compressed by WhatsApp) is kept as the WhatsApp file itself,
 * received through WhatsApp's Share → "DroidDeck agent" ([ShareToAgentActivity]). An HD photo is
 * kept as a screenshot of the photo open on screen.
 */
object PhotoStore {
    /** Larger than this on the long edge counts as HD. */
    const val HD_LONG_EDGE = 2560
    /** Toolify takes at most 8 MB per photo; stay under it. */
    const val MAX_BYTES = 7_500_000L
    /** A share counts for keep_photo only this soon after it arrived. */
    private const val SHARE_FRESH_MS = 60_000L

    data class Kept(val handle: String, val file: File, val mime: String, val width: Int, val height: Int, val source: String)

    private val kept = LinkedHashMap<String, Kept>()
    private var next = 1
    @Volatile private var shared: Triple<File, String, Long>? = null

    private fun dir(ctx: Context) = File(ctx.cacheDir, "agent-photos").apply { mkdirs() }

    /** Called when a run starts: forget the previous run's photos. */
    @Synchronized fun clear(ctx: Context) {
        kept.clear(); next = 1; shared = null
        dir(ctx).listFiles()?.forEach { it.delete() }
    }

    /** A photo shared to "DroidDeck agent" just arrived. */
    fun received(file: File, mime: String) { shared = Triple(file, mime, System.currentTimeMillis()) }

    /** Keeps the photo just shared to DroidDeck agent; throws when there is none or it is HD. */
    @Synchronized fun keepShared(ctx: Context, label: String?): Kept {
        val (file, mime, at) = shared ?: throw AgentError("No photo was shared to DroidDeck agent. In WhatsApp's photo viewer tap Share, then DroidDeck agent, then call keep_photo again.")
        if (System.currentTimeMillis() - at > SHARE_FRESH_MS) throw AgentError("The last photo shared to DroidDeck agent is more than a minute old. Share the photo again, then call keep_photo.")
        shared = null
        val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.path, o)
        if (o.outWidth <= 0) throw AgentError("The shared file is not a photo.")
        if (maxOf(o.outWidth, o.outHeight) > HD_LONG_EDGE || file.length() > MAX_BYTES) {
            file.delete()
            throw AgentError("This is an HD photo (${o.outWidth}x${o.outHeight}). Open it full screen and call keep_photo with source=\"screen\" instead.")
        }
        return add(ctx, file, mime.ifBlank { o.outMimeType ?: "image/jpeg" }, o.outWidth, o.outHeight, "WhatsApp file", label)
    }

    /** Keeps a full-resolution screenshot (for HD photos). */
    @Synchronized fun keepScreen(ctx: Context, shot: Shot, label: String?): Kept {
        val f = File(dir(ctx), "screen-${System.nanoTime()}.jpg").apply { writeBytes(shot.jpeg) }
        return add(ctx, f, "image/jpeg", shot.width, shot.height, "screenshot", label)
    }

    private fun add(ctx: Context, file: File, mime: String, w: Int, h: Int, source: String, label: String?): Kept {
        val handle = "photo-${next++}"
        val k = Kept(handle, file, mime, w, h, source)
        kept[handle] = k
        return k
    }

    fun dataUrl(handle: String): String? {
        val k = synchronized(this) { kept[handle] } ?: return null
        return "data:${k.mime};base64," + Base64.encodeToString(k.file.readBytes(), Base64.NO_WRAP)
    }

    fun isHandle(s: String) = Regex("^photo-\\d+$").matches(s)
}

/**
 * Share target "DroidDeck agent": takes the shared photo and returns straight away, so the agent
 * lands back in WhatsApp. Never sends anything anywhere by itself.
 */
class ShareToAgentActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        runCatching {
            @Suppress("DEPRECATION")
            val uri: Uri? = intent.getParcelableExtra(Intent.EXTRA_STREAM)
            if (uri != null) {
                val mime = contentResolver.getType(uri) ?: intent.type ?: "image/jpeg"
                if (mime.startsWith("image/")) {
                    val out = File(File(cacheDir, "agent-photos").apply { mkdirs() }, "shared-${System.nanoTime()}")
                    contentResolver.openInputStream(uri)?.use { input ->
                        out.outputStream().use { o ->
                            val buf = ByteArray(64 * 1024)
                            var total = 0L
                            while (true) {
                                val n = input.read(buf)
                                if (n < 0) break
                                total += n
                                if (total > 40_000_000L) break // far beyond any photo Toolify takes
                                o.write(buf, 0, n)
                            }
                        }
                    }
                    PhotoStore.received(out, mime)
                }
            }
        }
        finish()
        @Suppress("DEPRECATION") overridePendingTransition(0, 0)
    }
}
