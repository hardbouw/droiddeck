package za.co.hbit.droiddeck

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.app.Activity
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Path
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import java.io.DataOutputStream
import java.nio.ByteBuffer
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLSocket
import za.co.hbit.droiddeck.link.Frames
import za.co.hbit.droiddeck.link.proto.BulkOpen
import za.co.hbit.droiddeck.link.proto.Envelope
import za.co.hbit.droiddeck.link.proto.FileReply
import za.co.hbit.droiddeck.link.proto.InputEvent

/**
 * Remote control from the desktop without adb: taps, swipes, scrolling, text
 * and system buttons through the AccessibilityService. The user turns it on
 * once in Settings › Accessibility › Installed apps › DroidDeck.
 */
class ControlService : AccessibilityService() {
    companion object {
        @Volatile var instance: ControlService? = null
    }

    override fun onServiceConnected() {
        instance = this
    }

    override fun onUnbind(intent: Intent?): Boolean {
        instance = null
        return super.onUnbind(intent)
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {}
    override fun onInterrupt() {}

    fun realSize(): Pair<Int, Int> {
        val b = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        return b.width() to b.height()
    }

    fun gesture(path: Path, durationMs: Long) {
        val stroke = GestureDescription.StrokeDescription(path, 0, durationMs.coerceIn(1, 59_000))
        dispatchGesture(GestureDescription.Builder().addStroke(stroke).build(), null, null)
    }

    fun focused(): AccessibilityNodeInfo? = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
}

object RemoteControl {
    private var path: Path? = null
    private var downAt = 0L
    private var startX = 0f
    private var startY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private val main = Handler(Looper.getMainLooper())

    val available: Boolean get() = ControlService.instance != null

    fun handle(ev: InputEvent) {
        val svc = ControlService.instance ?: return
        main.post { runCatching { dispatch(svc, ev) }.onFailure { Log.w(LinkService.TAG, "input failed: $it") } }
    }

    private fun dispatch(svc: ControlService, ev: InputEvent) {
        val (rw, rh) = svc.realSize()
        fun mx(x: Int) = if (ev.width > 0) x.toFloat() * rw / ev.width else x.toFloat()
        fun my(y: Int) = if (ev.height > 0) y.toFloat() * rh / ev.height else y.toFloat()
        when (ev.kind) {
            InputEvent.Kind.TOUCH -> {
                val x = mx(ev.x).coerceIn(0f, rw - 1f)
                val y = my(ev.y).coerceIn(0f, rh - 1f)
                when (ev.action) {
                    0 -> {
                        path = Path().apply { moveTo(x, y) }
                        downAt = SystemClock.uptimeMillis()
                        startX = x; startY = y; lastX = x; lastY = y
                    }
                    2 -> path?.let {
                        if (kotlin.math.abs(x - lastX) + kotlin.math.abs(y - lastY) > 2f) {
                            it.lineTo(x, y); lastX = x; lastY = y
                        }
                    }
                    1 -> path?.let {
                        it.lineTo(x, y)
                        val moved = kotlin.math.abs(x - startX) + kotlin.math.abs(y - startY)
                        val held = SystemClock.uptimeMillis() - downAt
                        // A short, still press is a tap; otherwise replay the drag with its real duration.
                        val duration = if (moved < 12f && held < 350) 40L else held.coerceAtLeast(60)
                        svc.gesture(it, duration)
                        path = null
                    }
                }
            }
            InputEvent.Kind.SCROLL -> {
                val x = mx(ev.x)
                val y = my(ev.y)
                val dist = rh * 0.25f
                val p = Path().apply {
                    moveTo(x, y)
                    lineTo((x + ev.dx * dist).coerceIn(0f, rw - 1f), (y + ev.dy * dist).coerceIn(0f, rh - 1f))
                }
                svc.gesture(p, 180)
            }
            InputEvent.Kind.TEXT -> {
                val node = svc.focused() ?: return
                // Paste keeps the cursor position and works in every text field.
                svc.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("DroidDeck", ev.text))
                LinkService.instance?.lastFromDesktop = ev.text
                node.performAction(AccessibilityNodeInfo.ACTION_PASTE)
            }
            InputEvent.Kind.KEY -> key(svc, ev.name)
            InputEvent.Kind.GLOBAL -> global(svc, ev.name)
            else -> {}
        }
    }

    private fun key(svc: ControlService, name: String) {
        val node = svc.focused()
        when (name) {
            "enter" -> node?.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
            "backspace", "delete" -> {
                node ?: return
                val text = node.text?.toString() ?: return
                var start = node.textSelectionStart
                var end = node.textSelectionEnd
                if (start < 0 || end < 0) { start = text.length; end = text.length }
                val (a, b) = when {
                    start != end -> minOf(start, end) to maxOf(start, end)
                    name == "backspace" && start > 0 -> start - 1 to start
                    name == "delete" && start < text.length -> start to start + 1
                    else -> return
                }
                val newText = text.removeRange(a, b)
                node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply {
                    putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, newText)
                })
                node.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, Bundle().apply {
                    putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, a)
                    putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, a)
                })
            }
            "escape" -> svc.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
            else -> global(svc, name)
        }
    }

    private fun global(svc: ControlService, name: String) {
        val action = when (name) {
            "back" -> AccessibilityService.GLOBAL_ACTION_BACK
            "home" -> AccessibilityService.GLOBAL_ACTION_HOME
            "app_switch" -> AccessibilityService.GLOBAL_ACTION_RECENTS
            "notifications" -> AccessibilityService.GLOBAL_ACTION_NOTIFICATIONS
            "quick_settings" -> AccessibilityService.GLOBAL_ACTION_QUICK_SETTINGS
            "power", "power_dialog" -> AccessibilityService.GLOBAL_ACTION_POWER_DIALOG
            "lock" -> AccessibilityService.GLOBAL_ACTION_LOCK_SCREEN
            "screenshot" -> AccessibilityService.GLOBAL_ACTION_TAKE_SCREENSHOT
            else -> return
        }
        svc.performGlobalAction(action)
    }
}

/**
 * Screen mirroring over the link (no adb): MediaProjection → H.264 encoder →
 * the bulk connection, in the same framing as scrcpy-server so the desktop
 * reuses its decoder. Android asks the user for permission every session.
 */
object ScreenMirror {
    private const val CODEC_H264 = 0x68323634
    private const val FLAG_SESSION = 1L shl 63
    private const val FLAG_CONFIG = 1L shl 62
    private const val FLAG_KEY = 1L shl 61

    /** Consent results from MirrorConsentActivity: (resultCode, data) or null when declined. */
    val consent = LinkedBlockingQueue<Pair<Int, Intent?>>()

    fun run(svc: LinkService, sock: SSLSocket, open: BulkOpen) {
        val out = DataOutputStream(java.io.BufferedOutputStream(sock.outputStream, 256 * 1024))
        fun fail(msg: String) {
            runCatching { Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(false).setError(msg)).build()) }
            runCatching { sock.close() }
        }
        consent.clear()
        askConsent(svc)
        val (code, data) = consent.poll(90, TimeUnit.SECONDS) ?: return fail("No answer on the phone to the screen-capture prompt")
        if (code != Activity.RESULT_OK || data == null) return fail("Screen capture was declined on the phone")

        // Android 14+: the foreground service must hold the mediaProjection type before use.
        svc.startForeground(1, svc.currentNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
        val mpm = svc.getSystemService(MediaProjectionManager::class.java)
        val projection: MediaProjection = mpm.getMediaProjection(code, data) ?: return fail("Screen capture unavailable")

        val bounds = svc.getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        val maxSize = if (open.size > 0) open.size.toInt() else 1600
        val scale = minOf(1.0, maxSize.toDouble() / maxOf(bounds.width(), bounds.height()))
        val w = ((bounds.width() * scale).toInt() / 8) * 8
        val h = ((bounds.height() * scale).toInt() / 8) * 8
        val bitRate = if (open.mtime > 0) open.mtime.toInt() else 6_000_000

        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, bitRate)
            setInteger(MediaFormat.KEY_FRAME_RATE, 60)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 10)
            setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000)
        }
        val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        var display: VirtualDisplay? = null
        val handler = Handler(Looper.getMainLooper())
        projection.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() { runCatching { sock.close() } }
        }, handler)
        try {
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            val surface = codec.createInputSurface()
            display = projection.createVirtualDisplay("DroidDeck", w, h, svc.resources.displayMetrics.densityDpi,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, surface, null, null)
            codec.start()
            Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(true)).build())
            out.writeInt(CODEC_H264)
            out.writeInt((FLAG_SESSION ushr 32).toInt())
            out.writeInt(w)
            out.writeInt(h)
            out.flush()
            val info = MediaCodec.BufferInfo()
            val buf = ByteArray(512 * 1024)
            while (!sock.isClosed) {
                val idx = codec.dequeueOutputBuffer(info, 100_000)
                if (idx < 0) continue
                val bb: ByteBuffer = codec.getOutputBuffer(idx) ?: continue
                val len = info.size
                val bytes = if (len <= buf.size) buf else ByteArray(len)
                bb.position(info.offset)
                bb.get(bytes, 0, len)
                val config = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
                val key = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
                var pts = if (config) FLAG_CONFIG else info.presentationTimeUs
                if (key && !config) pts = pts or FLAG_KEY
                out.writeLong(pts)
                out.writeInt(len)
                out.write(bytes, 0, len)
                out.flush()
                codec.releaseOutputBuffer(idx, false)
            }
        } catch (e: Exception) {
            Log.i(LinkService.TAG, "mirroring ended: $e")
        } finally {
            runCatching { codec.stop() }
            runCatching { codec.release() }
            runCatching { display?.release() }
            runCatching { projection.stop() }
            runCatching { sock.close() }
            svc.startForeground(1, svc.currentNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        }
    }

    private fun askConsent(ctx: Context) {
        val i = Intent(ctx, MirrorConsentActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        // Background activity starts are allowed with "display over other apps";
        // otherwise the user taps the notification.
        if (Settings.canDrawOverlays(ctx)) {
            runCatching { ctx.startActivity(i); return }
        }
        val pi = PendingIntent.getActivity(ctx, 7, i, PendingIntent.FLAG_IMMUTABLE)
        val n = Notification.Builder(ctx, DroidDeckApp.CHANNEL_EVENTS).setSmallIcon(R.drawable.ic_tile)
            .setContentTitle(ctx.getString(R.string.mirror_request)).setContentText(ctx.getString(R.string.mirror_request_tap))
            .setContentIntent(pi).setAutoCancel(true).setCategory(Notification.CATEGORY_CALL)
            .setFullScreenIntent(pi, true).build()
        ctx.getSystemService(NotificationManager::class.java).notify(77, n)
    }
}

class MirrorConsentActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        getSystemService(NotificationManager::class.java).cancel(77)
        val mpm = getSystemService(MediaProjectionManager::class.java)
        // Ask for the whole screen (Android 14+ would otherwise default to a single app).
        val intent = if (android.os.Build.VERSION.SDK_INT >= 34) {
            mpm.createScreenCaptureIntent(android.media.projection.MediaProjectionConfig.createConfigForDefaultDisplay())
        } else {
            mpm.createScreenCaptureIntent()
        }
        startActivityForResult(intent, 1)
    }

    @Deprecated("simple one-shot result")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        ScreenMirror.consent.offer(resultCode to data)
        finish()
    }
}
