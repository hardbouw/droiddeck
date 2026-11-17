package za.co.hbit.droiddeck

import android.app.Notification
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.Drawable
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import android.util.Log
import java.io.ByteArrayOutputStream
import java.util.concurrent.ConcurrentHashMap
import za.co.hbit.droiddeck.link.proto.*

/**
 * Mirrors notifications to the desktop, performs replies/actions/dismissals,
 * turns call notifications into call alerts (answer/decline/silence) and
 * exposes the active media session (now playing + controls).
 */
class NotificationService : NotificationListenerService() {
    companion object {
        @Volatile var instance: NotificationService? = null
    }

    private val active = ConcurrentHashMap<String, StatusBarNotification>()
    private val iconCache = ConcurrentHashMap<String, ByteArray>()
    private var controller: MediaController? = null
    private var mutedRingForCall = false

    override fun onListenerConnected() {
        instance = this
        runCatching { activeNotifications?.forEach { active[it.key] = it } }
        setupMedia()
    }

    override fun onListenerDisconnected() {
        instance = null
    }

    private fun isRelevant(sbn: StatusBarNotification): Boolean {
        if (sbn.packageName == packageName) return false
        val n = sbn.notification
        if (n.flags and Notification.FLAG_GROUP_SUMMARY != 0) return false
        val ex = n.extras
        val title = ex.getCharSequence(Notification.EXTRA_TITLE)
        val text = ex.getCharSequence(Notification.EXTRA_TEXT)
        return !(title.isNullOrBlank() && text.isNullOrBlank())
    }

    private fun isCall(n: Notification): Boolean = n.category == Notification.CATEGORY_CALL

    private fun callState(n: Notification): CallEvent.State {
        val type = n.extras.getInt(Notification.EXTRA_CALL_TYPE, 0)
        return when {
            type == Notification.CallStyle.CALL_TYPE_INCOMING -> CallEvent.State.RINGING
            type == Notification.CallStyle.CALL_TYPE_ONGOING -> CallEvent.State.ACTIVE
            n.fullScreenIntent != null -> CallEvent.State.RINGING
            else -> CallEvent.State.ACTIVE
        }
    }

    private fun appName(pkg: String): String = runCatching {
        packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString()
    }.getOrDefault(pkg)

    private fun icon(pkg: String): ByteArray = iconCache.getOrPut(pkg) {
        runCatching { drawableToPng(packageManager.getApplicationIcon(pkg), 64) }.getOrDefault(ByteArray(0))
    }

    private fun toProto(sbn: StatusBarNotification): za.co.hbit.droiddeck.link.proto.Notification {
        val n = sbn.notification
        val ex = n.extras
        val title = ex.getCharSequence(Notification.EXTRA_TITLE)?.toString() ?: ""
        val big = ex.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()
        val text = big ?: ex.getCharSequence(Notification.EXTRA_TEXT)?.toString() ?: ""
        val b = za.co.hbit.droiddeck.link.proto.Notification.newBuilder()
            .setKey(sbn.key)
            .setPackage(sbn.packageName)
            .setAppName(appName(sbn.packageName))
            .setTitle(title)
            .setText(text)
            .setSubText(ex.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString() ?: "")
            .setPostedAt(sbn.postTime)
            .setIconPng(com.google.protobuf.ByteString.copyFrom(icon(sbn.packageName)))
            .setCategory(n.category ?: "")
            .setOngoing(sbn.isOngoing)
            .setClearable(sbn.isClearable)
            .setConversation(ex.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE)?.toString() ?: "")
        n.actions?.forEachIndexed { i, a ->
            val reply = a.remoteInputs?.any { it.allowFreeFormInput } == true
            b.addActions(NotificationActionInfo.newBuilder().setIndex(i).setTitle(a.title?.toString() ?: "").setIsReply(reply))
        }
        return b.build()
    }

    override fun onNotificationPosted(sbn: StatusBarNotification) {
        if (!isRelevant(sbn)) return
        active[sbn.key] = sbn
        val n = sbn.notification
        if (isCall(n)) {
            val ex = n.extras
            LinkService.broadcast(
                Envelope.newBuilder().setCall(
                    CallEvent.newBuilder().setKey(sbn.key).setState(callState(n))
                        .setCaller(ex.getCharSequence(Notification.EXTRA_TITLE)?.toString() ?: "")
                        .setNumber(ex.getCharSequence(Notification.EXTRA_TEXT)?.toString() ?: "")
                        .setPackage(sbn.packageName)
                ).build()
            )
            return
        }
        LinkService.broadcast(Envelope.newBuilder().setNotification(toProto(sbn)).build())
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification) {
        active.remove(sbn.key)
        if (isCall(sbn.notification)) {
            LinkService.broadcast(Envelope.newBuilder().setCall(CallEvent.newBuilder().setKey(sbn.key).setState(CallEvent.State.ENDED)).build())
            if (mutedRingForCall) {
                mutedRingForCall = false
                getSystemService(AudioManager::class.java).adjustStreamVolume(AudioManager.STREAM_RING, AudioManager.ADJUST_UNMUTE, 0)
            }
            return
        }
        LinkService.broadcast(Envelope.newBuilder().setNotificationRemoved(NotificationRemoved.newBuilder().setKey(sbn.key)).build())
    }

    fun resendAll(s: LinkService.Session) {
        for (sbn in active.values.sortedBy { it.postTime }) {
            if (isRelevant(sbn) && !isCall(sbn.notification)) runCatching { s.send(Envelope.newBuilder().setNotification(toProto(sbn)).build()) }
        }
    }

    fun performAction(a: NotificationAction) {
        val sbn = active[a.key] ?: return
        try {
            if (a.dismiss) {
                cancelNotification(a.key)
                return
            }
            val n = sbn.notification
            if (a.actionIndex < 0) {
                n.contentIntent?.send()
                return
            }
            val action = n.actions?.getOrNull(a.actionIndex) ?: return
            val inputs = action.remoteInputs
            if (!inputs.isNullOrEmpty() && a.replyText.isNotEmpty()) {
                val intent = Intent().addFlags(Intent.FLAG_RECEIVER_FOREGROUND)
                val results = Bundle()
                inputs.forEach { results.putCharSequence(it.resultKey, a.replyText) }
                RemoteInput.addResultsToIntent(inputs, intent, results)
                action.actionIntent.send(this, 0, intent)
            } else {
                action.actionIntent.send()
            }
        } catch (e: Exception) {
            Log.w(LinkService.TAG, "notification action failed: $e")
        }
    }

    private val answerWords = listOf("answer", "accept", "antwoord", "aanvaar")
    private val declineWords = listOf("decline", "reject", "hang up", "end", "weier", "lui af")

    fun callAction(c: CallAction) {
        val sbn = active[c.key]
        if (c.kind == CallAction.Kind.SILENCE) {
            getSystemService(AudioManager::class.java).adjustStreamVolume(AudioManager.STREAM_RING, AudioManager.ADJUST_MUTE, 0)
            mutedRingForCall = true
            return
        }
        val actions = sbn?.notification?.actions ?: return
        val words = if (c.kind == CallAction.Kind.ANSWER) answerWords else declineWords
        val semantic = if (c.kind == CallAction.Kind.ANSWER) Notification.Action.SEMANTIC_ACTION_CALL else -1
        val action = actions.firstOrNull { semantic > 0 && it.semanticAction == semantic }
            ?: actions.firstOrNull { a -> val t = a.title?.toString()?.lowercase() ?: ""; words.any { t.contains(it) } }
            ?: when (c.kind) {
                // CallStyle puts decline/hang up first and answer last.
                CallAction.Kind.ANSWER -> actions.lastOrNull()
                else -> actions.firstOrNull()
            }
        runCatching { action?.actionIntent?.send() }.onFailure { Log.w(LinkService.TAG, "call action failed: $it") }
    }

    // ---------- media ----------

    private val mediaCallback = object : MediaController.Callback() {
        override fun onPlaybackStateChanged(state: PlaybackState?) = pushMediaState()
        override fun onMetadataChanged(metadata: MediaMetadata?) = pushMediaState()
    }

    private fun setupMedia() {
        val msm = getSystemService(MediaSessionManager::class.java)
        val cn = ComponentName(this, NotificationService::class.java)
        runCatching {
            msm.addOnActiveSessionsChangedListener({ list -> pickController(list) }, cn)
            pickController(msm.getActiveSessions(cn))
        }
    }

    private fun pickController(list: List<MediaController>?) {
        val c = list?.firstOrNull { it.playbackState?.state == PlaybackState.STATE_PLAYING } ?: list?.firstOrNull()
        if (c?.sessionToken == controller?.sessionToken) return
        controller?.unregisterCallback(mediaCallback)
        controller = c
        c?.registerCallback(mediaCallback)
        pushMediaState()
    }

    private fun mediaEnvelope(): Envelope? {
        val c = controller ?: return null
        val md = c.metadata
        val am = getSystemService(AudioManager::class.java)
        val art = md?.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART) ?: md?.getBitmap(MediaMetadata.METADATA_KEY_ART)
        val b = MediaState.newBuilder()
            .setPackage(c.packageName)
            .setAppName(appName(c.packageName))
            .setTitle(md?.getString(MediaMetadata.METADATA_KEY_TITLE) ?: "")
            .setArtist(md?.getString(MediaMetadata.METADATA_KEY_ARTIST) ?: "")
            .setAlbum(md?.getString(MediaMetadata.METADATA_KEY_ALBUM) ?: "")
            .setPlaying(c.playbackState?.state == PlaybackState.STATE_PLAYING)
            .setDurationMs(md?.getLong(MediaMetadata.METADATA_KEY_DURATION) ?: 0)
            .setPositionMs(c.playbackState?.position ?: 0)
            .setVolume(am.getStreamVolume(AudioManager.STREAM_MUSIC))
            .setVolumeMax(am.getStreamMaxVolume(AudioManager.STREAM_MUSIC))
        if (art != null) {
            val scaled = Bitmap.createScaledBitmap(art, 128, 128, true)
            val out = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.PNG, 90, out)
            b.setArtPng(com.google.protobuf.ByteString.copyFrom(out.toByteArray()))
        }
        return Envelope.newBuilder().setMedia(b).build()
    }

    fun pushMediaState() {
        mediaEnvelope()?.let { LinkService.broadcast(it) }
    }

    fun resendMedia(s: LinkService.Session) {
        mediaEnvelope()?.let { runCatching { s.send(it) } }
    }

    fun mediaCommand(m: MediaCommand) {
        val t = controller?.transportControls
        if (t == null) {
            // No session: fall back to a media key event.
            val am = getSystemService(AudioManager::class.java)
            val code = when (m.kind) {
                MediaCommand.Kind.NEXT -> android.view.KeyEvent.KEYCODE_MEDIA_NEXT
                MediaCommand.Kind.PREVIOUS -> android.view.KeyEvent.KEYCODE_MEDIA_PREVIOUS
                MediaCommand.Kind.STOP -> android.view.KeyEvent.KEYCODE_MEDIA_STOP
                else -> android.view.KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE
            }
            am.dispatchMediaKeyEvent(android.view.KeyEvent(android.view.KeyEvent.ACTION_DOWN, code))
            am.dispatchMediaKeyEvent(android.view.KeyEvent(android.view.KeyEvent.ACTION_UP, code))
            return
        }
        when (m.kind) {
            MediaCommand.Kind.PLAY -> t.play()
            MediaCommand.Kind.PAUSE -> t.pause()
            MediaCommand.Kind.NEXT -> t.skipToNext()
            MediaCommand.Kind.PREVIOUS -> t.skipToPrevious()
            MediaCommand.Kind.STOP -> t.stop()
            else -> if (controller?.playbackState?.state == PlaybackState.STATE_PLAYING) t.pause() else t.play()
        }
    }
}

fun drawableToPng(d: Drawable, size: Int): ByteArray {
    val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
    val c = Canvas(bmp)
    d.setBounds(0, 0, size, size)
    d.draw(c)
    val out = ByteArrayOutputStream()
    bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
    return out.toByteArray()
}
