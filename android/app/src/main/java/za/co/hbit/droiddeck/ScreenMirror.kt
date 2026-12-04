package za.co.hbit.droiddeck

import android.app.Activity
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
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
import android.util.Log
import java.io.DataOutputStream
import java.nio.ByteBuffer
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLSocket
import za.co.hbit.droiddeck.link.Frames
import za.co.hbit.droiddeck.link.proto.BulkOpen
import za.co.hbit.droiddeck.link.proto.Envelope
import za.co.hbit.droiddeck.link.proto.FileReply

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
        val (code, data) = consent.poll(90, TimeUnit.SECONDS) ?: return fail(svc.getString(R.string.mirror_no_answer))
        if (code != Activity.RESULT_OK || data == null) return fail(svc.getString(R.string.mirror_declined))

        var projection: MediaProjection? = null
        var codec: MediaCodec? = null
        var display: VirtualDisplay? = null
        var started = false
        val dm = svc.getSystemService(DisplayManager::class.java)
        val screen = dm.getDisplay(android.view.Display.DEFAULT_DISPLAY)
        val maxSize = if (open.size > 0) open.size.toInt() else 1600
        val bitRate = if (open.mtime > 0) open.mtime.toInt() else 6_000_000
        /** Encoder size for the current rotation (the natural size, swapped when sideways). */
        fun size(): Pair<Int, Int> {
            val mode = screen.mode
            val sideways = screen.rotation == android.view.Surface.ROTATION_90 || screen.rotation == android.view.Surface.ROTATION_270
            val nw = minOf(mode.physicalWidth, mode.physicalHeight)
            val nh = maxOf(mode.physicalWidth, mode.physicalHeight)
            val (bw, bh) = if (sideways) nh to nw else nw to nh
            val scale = minOf(1.0, maxSize.toDouble() / maxOf(bw, bh))
            return ((bw * scale).toInt() / 8) * 8 to ((bh * scale).toInt() / 8) * 8
        }
        val handler = Handler(Looper.getMainLooper())
        // MI1: when the phone turns, the encoder is rebuilt at the new size and a new
        // session header tells the desktop (one virtual display per projection on
        // Android 14+, so it is resized rather than recreated).
        val rotated = java.util.concurrent.atomic.AtomicBoolean(false)
        var current = size()
        val listener = object : DisplayManager.DisplayListener {
            override fun onDisplayAdded(id: Int) {}
            override fun onDisplayRemoved(id: Int) {}
            override fun onDisplayChanged(id: Int) {
                if (id == android.view.Display.DEFAULT_DISPLAY && size() != current) rotated.set(true)
            }
        }
        // One try from the first step that holds anything, so a failure anywhere stops
        // the projection and drops the mediaProjection service type again (A16).
        try {
            // Android 14+: the foreground service must hold the mediaProjection type before use.
            svc.startForeground(1, svc.currentNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
            val mpm = svc.getSystemService(MediaProjectionManager::class.java)
            val mp = mpm.getMediaProjection(code, data) ?: throw IllegalStateException(svc.getString(R.string.mirror_unavailable))
            projection = mp
            mp.registerCallback(object : MediaProjection.Callback() {
                override fun onStop() { runCatching { sock.close() } }
            }, handler)
            dm.registerDisplayListener(listener, handler)
            val info = MediaCodec.BufferInfo()
            val buf = ByteArray(512 * 1024)
            while (!sock.isClosed) {
                current = size()
                val (w, h) = current
                rotated.set(false)
                val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h).apply {
                    setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                    setInteger(MediaFormat.KEY_BIT_RATE, bitRate)
                    setInteger(MediaFormat.KEY_FRAME_RATE, 60)
                    setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 10)
                    setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000)
                }
                val enc = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                codec = enc
                enc.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                val surface = enc.createInputSurface()
                val d = display
                if (d == null) {
                    display = mp.createVirtualDisplay("DroidDeck", w, h, svc.resources.displayMetrics.densityDpi,
                        DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, surface, null, null)
                } else {
                    d.resize(w, h, svc.resources.displayMetrics.densityDpi)
                    d.surface = surface
                }
                enc.start()
                if (!started) {
                    started = true
                    Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(true)).build())
                    out.writeInt(CODEC_H264)
                }
                out.writeInt((FLAG_SESSION ushr 32).toInt())
                out.writeInt(w)
                out.writeInt(h)
                out.flush()
                while (!sock.isClosed && !rotated.get()) {
                    val idx = enc.dequeueOutputBuffer(info, 100_000)
                    if (idx < 0) continue
                    val bb: ByteBuffer = enc.getOutputBuffer(idx) ?: continue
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
                    enc.releaseOutputBuffer(idx, false)
                }
                display?.surface = null
                runCatching { enc.stop() }
                runCatching { enc.release() }
                runCatching { surface.release() }
                codec = null
            }
        } catch (e: Exception) {
            Log.i(LinkService.TAG, "mirroring ended: $e")
            // Before the stream started the desktop is still waiting for a reply.
            if (!started) fail(e.message ?: e.toString())
        } finally {
            runCatching { dm.unregisterDisplayListener(listener) }
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            runCatching { display?.release() }
            runCatching { projection?.stop() }
            runCatching { sock.close() }
            runCatching { svc.startForeground(1, svc.currentNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE) }
        }
    }

    private fun askConsent(ctx: Context) {
        val i = Intent(ctx, MirrorConsentActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        // No "display over other apps" (D4): the user taps the notification.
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
