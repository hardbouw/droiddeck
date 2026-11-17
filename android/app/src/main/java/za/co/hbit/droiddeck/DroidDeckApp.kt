package za.co.hbit.droiddeck

import android.app.Application
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.Ringtone
import android.media.RingtoneManager
import android.os.Handler
import android.os.Looper
import android.util.Log
import za.co.hbit.droiddeck.link.Identity
import za.co.hbit.droiddeck.link.Store
import za.co.hbit.droiddeck.link.proto.ClipboardUpdate
import za.co.hbit.droiddeck.link.proto.Envelope

class DroidDeckApp : Application() {
    companion object {
        const val CHANNEL_SERVICE = "service"
        const val CHANNEL_EVENTS = "events"
    }

    lateinit var store: Store

    override fun onCreate() {
        super.onCreate()
        store = Store(this)
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL_SERVICE, getString(R.string.channel_service), NotificationManager.IMPORTANCE_MIN))
        nm.createNotificationChannel(NotificationChannel(CHANNEL_EVENTS, getString(R.string.channel_events), NotificationManager.IMPORTANCE_HIGH))
        Thread { runCatching { Identity.ensure() } }.start()
        LinkService.start(this)
    }

    private var nid = 100

    fun notifyText(title: String, text: String) {
        val n = Notification.Builder(this, CHANNEL_EVENTS).setSmallIcon(R.drawable.ic_tile).setContentTitle(title).setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text)).setAutoCancel(true).build()
        getSystemService(NotificationManager::class.java).notify(nid++, n)
    }

    fun notifyIntent(title: String, text: String, intent: Intent) {
        val pi = PendingIntent.getActivity(this, nid, intent, PendingIntent.FLAG_IMMUTABLE)
        val n = Notification.Builder(this, CHANNEL_EVENTS).setSmallIcon(R.drawable.ic_tile).setContentTitle(title).setContentText(text)
            .setContentIntent(pi).setAutoCancel(true).build()
        getSystemService(NotificationManager::class.java).notify(nid++, n)
    }

    /** Send text to every connected desktop. Returns false if none is connected. */
    fun sendClipboardText(text: String): Boolean {
        if (text.isEmpty()) return false
        if (text == LinkService.instance?.lastFromDesktop) return true
        return LinkService.broadcast(
            Envelope.newBuilder().setClipboard(ClipboardUpdate.newBuilder().setText(text).setTs(System.currentTimeMillis())).build()
        )
    }
}

/**
 * Background clipboard (Android 10+ blocks apps from reading it while not in
 * focus). With READ_LOGS (granted by the desktop over adb during USB pairing)
 * we watch the system log for the clipboard service refusing us — which happens
 * whenever the clipboard changes — then briefly open an invisible activity that
 * may read it. That activity start needs "Display over other apps", which the
 * desktop also enables over adb.
 */
class ClipboardLogWatcher(private val ctx: Context) {
    @Volatile private var running = false
    private var proc: Process? = null
    private val main = Handler(Looper.getMainLooper())
    private var lastTrigger = 0L

    private val listener = ClipboardManager.OnPrimaryClipChangedListener { }

    fun start() {
        if (ctx.checkSelfPermission(android.Manifest.permission.READ_LOGS) != PackageManager.PERMISSION_GRANTED) return
        running = true
        // Registering a listener makes the system log a denial for us on every change.
        main.post { ctx.getSystemService(ClipboardManager::class.java).addPrimaryClipChangedListener(listener) }
        Thread({
            try {
                val p = Runtime.getRuntime().exec(arrayOf("logcat", "-T", "1", "ClipboardService:E", "*:S"))
                proc = p
                p.inputStream.bufferedReader().useLines { lines ->
                    for (line in lines) {
                        if (!running) break
                        if (line.contains(ctx.packageName) && System.currentTimeMillis() - lastTrigger > 800) {
                            lastTrigger = System.currentTimeMillis()
                            if (LinkService.connectedNames().isNotEmpty()) {
                                main.post {
                                    runCatching {
                                        ctx.startActivity(Intent(ctx, ClipboardActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION))
                                    }
                                }
                            }
                        }
                    }
                }
            } catch (e: Exception) {
                Log.w(LinkService.TAG, "clipboard watcher: $e")
            }
        }, "dd-clip-watch").start()
    }

    fun stop() {
        running = false
        proc?.destroy()
        runCatching { ctx.getSystemService(ClipboardManager::class.java).removePrimaryClipChangedListener(listener) }
    }
}

/** "Find my phone": ring at full alarm volume until stopped (max 60 s). */
object FindPhone {
    private var ringtone: Ringtone? = null
    private var savedVolume = -1

    fun start(ctx: Context) {
        stop(ctx)
        val am = ctx.getSystemService(AudioManager::class.java)
        savedVolume = am.getStreamVolume(AudioManager.STREAM_ALARM)
        am.setStreamVolume(AudioManager.STREAM_ALARM, am.getStreamMaxVolume(AudioManager.STREAM_ALARM), 0)
        val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE) ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM)
        ringtone = RingtoneManager.getRingtone(ctx, uri)?.apply {
            audioAttributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).build()
            isLooping = true
            play()
        }
        val stopPi = PendingIntent.getBroadcast(ctx, 1, Intent(ctx, ActionReceiver::class.java).setAction(ActionReceiver.STOP_FIND), PendingIntent.FLAG_IMMUTABLE)
        val n = Notification.Builder(ctx, DroidDeckApp.CHANNEL_EVENTS).setSmallIcon(R.drawable.ic_tile)
            .setContentTitle(ctx.getString(R.string.find_phone)).setOngoing(true)
            .addAction(Notification.Action.Builder(null, ctx.getString(R.string.stop), stopPi).build())
            .setDeleteIntent(stopPi).build()
        ctx.getSystemService(NotificationManager::class.java).notify(42, n)
        Handler(Looper.getMainLooper()).postDelayed({ stop(ctx) }, 60_000)
    }

    fun stop(ctx: Context) {
        ringtone?.stop()
        ringtone = null
        if (savedVolume >= 0) {
            ctx.getSystemService(AudioManager::class.java).setStreamVolume(AudioManager.STREAM_ALARM, savedVolume, 0)
            savedVolume = -1
        }
        ctx.getSystemService(NotificationManager::class.java).cancel(42)
    }
}

class ActionReceiver : BroadcastReceiver() {
    companion object {
        const val STOP_FIND = "za.co.hbit.droiddeck.STOP_FIND"
    }

    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == STOP_FIND) FindPhone.stop(context)
    }
}

class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        LinkService.start(context)
    }
}
