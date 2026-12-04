package za.co.hbit.droiddeck

import android.app.Activity
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import android.widget.Toast
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import javax.net.ssl.SSLSocket
import za.co.hbit.droiddeck.link.Frames
import za.co.hbit.droiddeck.link.proto.BulkOpen
import za.co.hbit.droiddeck.link.proto.Envelope
import za.co.hbit.droiddeck.link.proto.FileReply

/**
 * DroidDeck updates sent from the desktop over the link. The download runs in
 * the foreground service (with wake + Wi-Fi locks), so it keeps going while
 * other apps are open or the screen is off. When the APK is complete and
 * checked, the phone shows "Update ready — tap to install".
 */
object SelfUpdate {
    private const val NOTIF_PROGRESS = 501
    private const val NOTIF_READY = 502

    fun updateFile(ctx: Context) = File(File(ctx.getExternalFilesDir(null), "updates").apply { mkdirs() }, "DroidDeck-update.apk")

    fun receive(svc: LinkService, sock: SSLSocket, input: DataInputStream, open: BulkOpen) {
        val out = DataOutputStream(sock.outputStream)
        val nm = svc.getSystemService(NotificationManager::class.java)
        val wake = svc.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "DroidDeck:update")
        @Suppress("DEPRECATION")
        val wifi = svc.applicationContext.getSystemService(WifiManager::class.java).createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "DroidDeck:update")
        val target = updateFile(svc)
        val part = File(target.parentFile, target.name + ".part")
        try {
            wake.acquire(30 * 60 * 1000L)
            wifi.acquire()
            sock.soTimeout = 60_000
            val total = open.size
            var done = 0L
            var lastShown = -1
            val buf = ByteArray(256 * 1024)
            FileOutputStream(part).use { fo ->
                while (done < total) {
                    val n = input.read(buf, 0, minOf(buf.size.toLong(), total - done).toInt())
                    if (n < 0) throw java.io.IOException(svc.getString(R.string.update_connection_lost, done / 1024))
                    fo.write(buf, 0, n)
                    done += n
                    val pct = if (total > 0) (done * 100 / total).toInt() else 0
                    if (pct != lastShown) {
                        lastShown = pct
                        nm.notify(NOTIF_PROGRESS, progress(svc, pct))
                    }
                }
            }
            nm.cancel(NOTIF_PROGRESS)
            val info = verify(svc, part)
            if (target.exists()) target.delete()
            // Only say "ready" when the checked APK really is in place (A16).
            if (!part.renameTo(target)) throw java.io.IOException(svc.getString(R.string.update_save_failed))
            Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(true)).build())
            notifyReady(svc, info.versionName ?: "")
        } catch (e: Exception) {
            Log.w(LinkService.TAG, "update download failed: $e")
            nm.cancel(NOTIF_PROGRESS)
            part.delete()
            runCatching { Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(false).setError(e.message ?: e.toString())).build()) }
            (svc.application as DroidDeckApp).notifyText(svc.getString(R.string.update_failed), e.message ?: e.toString())
        } finally {
            runCatching { wifi.release() }
            runCatching { if (wake.isHeld) wake.release() }
            runCatching { sock.close() }
        }
    }

    /** Same package, same signing key, not older than what's installed. */
    private fun verify(ctx: Context, apk: File): PackageInfo {
        val pm = ctx.packageManager
        val flags = PackageManager.GET_SIGNING_CERTIFICATES
        val info = pm.getPackageArchiveInfo(apk.absolutePath, flags) ?: throw IllegalStateException(ctx.getString(R.string.update_not_apk))
        if (info.packageName != ctx.packageName) throw IllegalStateException(ctx.getString(R.string.update_wrong_package, info.packageName))
        val mine = pm.getPackageInfo(ctx.packageName, flags)
        fun certs(p: PackageInfo): Set<String> = p.signingInfo?.apkContentsSigners?.map { sha(it.toByteArray()) }?.toSet() ?: emptySet()
        if (certs(info).isEmpty() || certs(info) != certs(mine)) {
            throw IllegalStateException(ctx.getString(R.string.update_wrong_key))
        }
        if (info.longVersionCode < mine.longVersionCode) {
            throw IllegalStateException(ctx.getString(R.string.update_older, info.longVersionCode, mine.longVersionCode))
        }
        return info
    }

    private fun sha(b: ByteArray) = MessageDigest.getInstance("SHA-256").digest(b).joinToString("") { "%02x".format(it) }

    private fun progress(ctx: Context, pct: Int): Notification =
        Notification.Builder(ctx, DroidDeckApp.CHANNEL_SERVICE)
            .setSmallIcon(R.drawable.ic_tile)
            .setContentTitle(ctx.getString(R.string.update_downloading))
            .setContentText("$pct%")
            .setProgress(100, pct, false)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .build()

    private fun notifyReady(ctx: Context, version: String) {
        val pi = PendingIntent.getActivity(ctx, 9, Intent(ctx, InstallUpdateActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val n = Notification.Builder(ctx, DroidDeckApp.CHANNEL_EVENTS)
            .setSmallIcon(R.drawable.ic_tile)
            .setContentTitle(ctx.getString(R.string.update_ready))
            .setContentText(ctx.getString(R.string.update_ready_text, version))
            .setContentIntent(pi)
            .setAutoCancel(true)
            .addAction(Notification.Action.Builder(null, ctx.getString(R.string.update_install), pi).build())
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(NOTIF_READY, n)
    }

    /** Hand the APK to Android's package installer (it asks the user to confirm). */
    fun install(activity: Activity) {
        val apk = updateFile(activity)
        if (!apk.exists()) {
            Toast.makeText(activity, R.string.update_missing, Toast.LENGTH_LONG).show()
            return
        }
        val installer = activity.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(activity.packageName)
            setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
        }
        val id = installer.createSession(params)
        installer.openSession(id).use { session ->
            apk.inputStream().use { input ->
                session.openWrite("base.apk", 0, apk.length()).use { out ->
                    input.copyTo(out)
                    session.fsync(out)
                }
            }
            val status = PendingIntent.getBroadcast(
                activity, id, Intent(activity, InstallStatusReceiver::class.java),
                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )
            session.commit(status.intentSender)
        }
        activity.getSystemService(NotificationManager::class.java).cancel(NOTIF_READY)
    }
}

/** Opened from the "Update ready" notification. */
class InstallUpdateActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // First time only: Android asks to allow DroidDeck to install apps.
        if (!packageManager.canRequestPackageInstalls()) {
            Toast.makeText(this, R.string.update_allow_sources, Toast.LENGTH_LONG).show()
            startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")))
            waitingForPermission = true
            return
        }
        go()
    }

    private var waitingForPermission = false

    override fun onResume() {
        super.onResume()
        if (waitingForPermission && packageManager.canRequestPackageInstalls()) {
            waitingForPermission = false
            go()
        }
    }

    private fun go() {
        runCatching { SelfUpdate.install(this) }.onFailure {
            Toast.makeText(this, getString(R.string.update_failed) + ": " + it.message, Toast.LENGTH_LONG).show()
        }
        finish()
    }
}

/** Receives the installer's status; shows the confirmation screen when needed. */
class InstallStatusReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT) ?: return
                confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                runCatching { context.startActivity(confirm) }
            }
            PackageInstaller.STATUS_SUCCESS -> SelfUpdate.updateFile(context).delete()
            else -> {
                val msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: context.getString(R.string.update_install_failed)
                (context.applicationContext as DroidDeckApp).notifyText(context.getString(R.string.update_failed), msg)
            }
        }
    }
}
