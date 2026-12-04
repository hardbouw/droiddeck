package za.co.hbit.droiddeck

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.media.AudioManager
import android.media.MediaScannerConnection
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.Uri
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.StatFs
import android.os.storage.StorageManager
import android.provider.ContactsContract
import android.provider.Settings
import android.util.Log
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.util.concurrent.CopyOnWriteArrayList
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket
import za.co.hbit.droiddeck.link.Frames
import za.co.hbit.droiddeck.link.Identity
import za.co.hbit.droiddeck.link.proto.*

/**
 * Foreground service: TLS 1.3 link server on port 47100 (also reached over USB
 * via `adb forward`), advertised over NSD as _droiddeck._tcp. Desktops must be
 * paired (certificate pinned) to connect.
 */
class LinkService : Service() {
    companion object {
        const val TAG = "DroidDeck"
        const val PORT = 47100
        /** 2: ClipboardRequest (2026-12-04). */
        const val PROTOCOL = 2
        /** Connections allowed in the handshake at once (A14). */
        const val MAX_PRE_AUTH = 32
        /** Longest desktop clip put on the phone clipboard (binder limit, A7). */
        const val CLIP_MAX_CHARS = 200_000
        @Volatile var instance: LinkService? = null

        /** Start the link service. Only in the phone's main user: a copy in Samsung's
         *  Dual Messenger profile would fight the real app for port 47100 (A3).
         *  From the background Android 12+ may refuse the start (A9): the app
         *  then starts it the next time it is opened. */
        fun start(ctx: Context) {
            if (!ctx.getSystemService(android.os.UserManager::class.java).isSystemUser) {
                Log.w(TAG, "not the main user: link service not started")
                return
            }
            try {
                ctx.startForegroundService(Intent(ctx, LinkService::class.java))
            } catch (e: Exception) {
                Log.w(TAG, "link service not started: $e")
            }
        }

        fun broadcast(env: Envelope): Boolean = instance?.broadcast(env) ?: false
        fun connectedNames(): List<String> = instance?.sessions?.map { it.name } ?: emptyList()

        /** A desktop was removed on the phone: drop its live connections at once (A4). */
        fun dropDesktop(fingerprint: String) {
            val svc = instance ?: return
            // Closing a TLS socket writes to the network: not on the main thread.
            Thread {
                for ((sock, fp) in svc.peers) {
                    if (fp.equals(fingerprint, ignoreCase = true)) runCatching { sock.close() }
                }
            }.start()
        }
    }

    /** Every connection that passed the handshake, with its desktop's certificate (A4). */
    private val peers = java.util.concurrent.ConcurrentHashMap<SSLSocket, String>()

    inner class Session(val socket: SSLSocket, val name: String) {
        private val out = DataOutputStream(BufferedOutputStream(socket.outputStream, 64 * 1024))
        @Synchronized fun send(env: Envelope) = Frames.write(out, env)
        fun close() = runCatching { socket.close() }
    }

    val sessions = CopyOnWriteArrayList<Session>()
    private var server: SSLServerSocket? = null
    @Volatile private var running = false
    private var nsdListener: NsdManager.RegistrationListener? = null
    private val main = Handler(Looper.getMainLooper())
    private lateinit var app: DroidDeckApp

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        app = application as DroidDeckApp
        instance = this
        startForeground(1, statusNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        running = true
        Thread({ writeDeviceIdFile() }, "dd-device-id").start()
        Thread(::serve, "dd-link-server").start()
        registerNsd()
        watchNetwork()
        registerReceiver(batteryReceiver, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int = START_STICKY

    override fun onDestroy() {
        running = false
        instance = null
        sender.shutdownNow()
        runCatching { server?.close() }
        sessions.forEach { it.close() }
        runCatching { unregisterReceiver(batteryReceiver) }
        networkCallback?.let { runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it) } }
        main.removeCallbacksAndMessages(null)
        unregisterNsd()
        super.onDestroy()
    }

    /** The desktop reads this over adb to match the USB device to the pairing.
     *  Shared storage may not be ready right after boot, so it is retried (A17). */
    private fun writeDeviceIdFile() {
        val id = app.store.deviceId
        for (attempt in 0 until 10) {
            val ok = runCatching {
                val f = File(getExternalFilesDir(null) ?: error("no external files dir"), "device-id")
                if (!f.isFile || f.readText() != id) f.writeText(id)
            }.isSuccess
            if (ok || !running) return
            Thread.sleep(3000L * (attempt + 1))
        }
        Log.w(TAG, "could not write the device-id file")
    }

    fun refreshNotification() {
        getSystemService(NotificationManager::class.java).notify(1, statusNotification())
    }

    fun currentNotification(): Notification = statusNotification()

    private fun statusNotification(): Notification {
        val names = sessions.map { it.name }.distinct()
        val text = when {
            Identity.keyMissing -> getString(R.string.key_missing_short)
            serverError != null -> getString(R.string.service_error, serverError)
            names.isEmpty() -> getString(R.string.service_running)
            else -> getString(R.string.service_connected, names.joinToString())
        }
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, DroidDeckApp.CHANNEL_SERVICE)
            .setSmallIcon(R.drawable.ic_tile)
            .setContentTitle(getString(R.string.app_name))
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .build()
    }

    // ---------- NSD: retried with backoff and redone when Wi-Fi changes (A12) ----------

    private var nsdRetry = 0
    @Volatile private var nsdStartedAt = 0L
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private val reRegisterNsd = Runnable { unregisterNsd(); registerNsd() }

    private fun scheduleNsd(delayMs: Long) {
        main.removeCallbacks(reRegisterNsd)
        if (running) main.postDelayed(reRegisterNsd, delayMs)
    }

    private fun unregisterNsd() {
        nsdListener?.let { runCatching { (getSystemService(NSD_SERVICE) as NsdManager).unregisterService(it) } }
        nsdListener = null
    }

    /** Re-advertise when a Wi-Fi network appears, changes address or goes away. */
    private fun watchNetwork() {
        val cm = getSystemService(ConnectivityManager::class.java)
        val seen = java.util.concurrent.ConcurrentHashMap<Network, String>()
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onLinkPropertiesChanged(network: Network, lp: LinkProperties) {
                val key = lp.linkAddresses.map { it.toString() }.sorted().joinToString()
                val old = seen.put(network, key)
                // The first report for the network we just registered on needs nothing.
                val fresh = old == null && android.os.SystemClock.elapsedRealtime() - nsdStartedAt < 5000
                if (old != key && !fresh) main.post { nsdRetry = 0; scheduleNsd(2000) }
            }
            override fun onLost(network: Network) {
                seen.remove(network)
                main.post { nsdRetry = 0; scheduleNsd(2000) }
            }
        }
        val req = NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build()
        runCatching { cm.registerNetworkCallback(req, cb) }.onSuccess { networkCallback = cb }
            .onFailure { Log.w(TAG, "network callback: $it") }
    }

    private fun registerNsd() {
        if (!running || nsdListener != null) return
        nsdStartedAt = android.os.SystemClock.elapsedRealtime()
        val info = NsdServiceInfo().apply {
            serviceName = "DroidDeck ${Build.MODEL}"
            serviceType = "_droiddeck._tcp"
            port = PORT
            setAttribute("id", app.store.deviceId)
            setAttribute("name", deviceName())
            setAttribute("v", PROTOCOL.toString())
        }
        val l = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(i: NsdServiceInfo) {
                Log.i(TAG, "NSD registered ${i.serviceName}")
                main.post { nsdRetry = 0 }
            }
            override fun onRegistrationFailed(i: NsdServiceInfo, e: Int) {
                Log.w(TAG, "NSD failed $e")
                val me = this
                main.post { if (nsdListener === me) { nsdListener = null; retryNsdLater() } }
            }
            override fun onServiceUnregistered(i: NsdServiceInfo) {}
            override fun onUnregistrationFailed(i: NsdServiceInfo, e: Int) {}
        }
        nsdListener = l
        try {
            (getSystemService(NSD_SERVICE) as NsdManager).registerService(info, NsdManager.PROTOCOL_DNS_SD, l)
        } catch (e: Exception) {
            Log.w(TAG, "NSD register: $e")
            nsdListener = null
            retryNsdLater()
        }
    }

    /** 5 s, 10 s, 20 s … up to 5 minutes. */
    private fun retryNsdLater() {
        val delay = minOf(300_000L, 5_000L shl nsdRetry.coerceAtMost(6))
        nsdRetry++
        scheduleNsd(delay)
    }

    fun deviceName(): String = Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL

    /** Why the link server is not listening (shown in the status notification), or null (A3, A6). */
    @Volatile private var serverError: String? = null

    private fun setServerError(e: String?) {
        if (e != serverError) {
            serverError = e
            refreshNotification()
        }
    }

    /** Connection threads. Only [MAX_PRE_AUTH] of them may still be in the
     *  handshake or waiting for the first frame (A14). */
    private val connExec = java.util.concurrent.Executors.newCachedThreadPool { r -> Thread(r, "dd-link-conn") }
    private val preAuth = java.util.concurrent.Semaphore(MAX_PRE_AUTH)

    private fun serve() {
        while (running) {
            var s: SSLServerSocket? = null
            try {
                Identity.ensure()
                val ctx = Identity.context { app.store.isTrusted(it) }
                s = ctx.serverSocketFactory.createServerSocket(PORT) as SSLServerSocket
                s.enabledProtocols = Identity.protocols
                s.needClientAuth = true
                s.reuseAddress = true
                server = s
                setServerError(null)
                Log.i(TAG, "link server on $PORT, cert ${Identity.shortFingerprint(Identity.fingerprint)}")
                while (running) {
                    val sock = s.accept() as SSLSocket
                    if (!preAuth.tryAcquire()) {
                        Log.w(TAG, "too many connections still in the handshake; refused one")
                        runCatching { sock.close() }
                        continue
                    }
                    try {
                        connExec.execute { handle(sock) }
                    } catch (e: Exception) {
                        preAuth.release()
                        runCatching { sock.close() }
                    }
                }
            } catch (t: Throwable) {
                // Throwable: an OutOfMemoryError must not end the server thread for good (A6).
                if (running) {
                    Log.w(TAG, "link server: $t")
                    setServerError(t.message ?: t.toString())
                }
            } finally {
                // Always close the old listener, or the next bind fails for ever (A6).
                runCatching { s?.close() }
                if (server === s) server = null
            }
            if (running) runCatching { Thread.sleep(2000) }
        }
    }

    private fun handle(sock: SSLSocket) {
        var waiting = true
        fun admitted() {
            if (waiting) {
                waiting = false
                preAuth.release()
            }
        }
        try {
            // 10 s for the handshake and the first frame (A14), then the normal limit.
            sock.soTimeout = 10_000
            sock.tcpNoDelay = true
            sock.startHandshake()
            val peer = Identity.sha256Hex(sock.session.peerCertificates[0].encoded)
            val input = DataInputStream(BufferedInputStream(sock.inputStream, 64 * 1024))
            val first = Frames.read(input)
            admitted()
            sock.soTimeout = 60_000
            peers[sock] = peer
            // Checked again after registering, so a desktop removed meanwhile (or a
            // resumed TLS session) can't slip through (A4).
            if (!app.store.isTrusted(peer)) {
                runCatching { sock.close() }
                return
            }
            when (first.bodyCase) {
                Envelope.BodyCase.HELLO -> control(sock, input, first, app.store.nameFor(peer).ifEmpty { first.hello.name })
                Envelope.BodyCase.BULK_OPEN ->
                    when (first.bulkOpen.op) {
                        BulkOpen.Op.MIRROR -> ScreenMirror.run(this, sock, first.bulkOpen)
                        BulkOpen.Op.UPDATE -> SelfUpdate.receive(this, sock, input, first.bulkOpen)
                        else -> bulk(sock, input, first.bulkOpen)
                    }
                else -> sock.close()
            }
        } catch (t: Throwable) {
            // Throwable: an Error here would otherwise crash the whole app (A7).
            Log.i(TAG, "connection ended: $t")
            runCatching { sock.close() }
        } finally {
            admitted()
            peers.remove(sock)
        }
    }

    private fun control(sock: SSLSocket, input: DataInputStream, hello: Envelope, name: String) {
        val session = Session(sock, if (hello.hello.name.isNotEmpty()) hello.hello.name else name)
        try {
            session.send(Envelope.newBuilder().setReplyTo(hello.id).setHello(myHello()).build())
            sessions.add(session)
            refreshNotification()
            // Initial state for the new desktop.
            batteryEnvelope()?.let { session.send(it) }
            while (running) {
                val env = Frames.read(input)
                // A failing handler answers with an error instead of dropping the link (A7).
                try {
                    dispatch(session, env)
                } catch (e: Exception) {
                    Log.w(TAG, "${env.bodyCase} failed: $e")
                    if (env.id != 0L) reply(session, env, errorReply(e))
                }
            }
        } finally {
            sessions.remove(session)
            session.close()
            refreshNotification()
        }
    }

    private fun myHello(): Hello {
        val perms = mutableListOf<String>()
        if (android.os.Environment.isExternalStorageManager()) perms += "files"
        if (checkSelfPermission(android.Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED) perms += "contacts"
        perms += "mirror"
        return Hello.newBuilder()
            .setDeviceId(app.store.deviceId)
            .setName(deviceName())
            .setModel(Build.MODEL)
            .setManufacturer(Build.MANUFACTURER)
            .setAndroidVersion(Build.VERSION.RELEASE)
            .setProtocol(PROTOCOL)
            .setAppVersion(BuildConfigInfo.versionName(this))
            .addAllPermissions(perms)
            .build()
    }

    /** Single sender thread: callers may be on the main thread (notification
     *  and media callbacks), where Android forbids network I/O. */
    private val sender = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "dd-link-send") }

    fun broadcast(env: Envelope): Boolean {
        if (sessions.isEmpty()) return false
        sender.execute {
            for (s in sessions) {
                try {
                    s.send(env)
                } catch (e: Exception) {
                    Log.w(TAG, "send to ${s.name} failed: $e")
                    sessions.remove(s)
                    s.close()
                    refreshNotification()
                }
            }
        }
        return true
    }

    private fun reply(s: Session, req: Envelope, b: Envelope.Builder) {
        runCatching { s.send(b.setReplyTo(req.id).build()) }
    }

    private fun errorReply(t: Throwable): Envelope.Builder =
        Envelope.newBuilder().setError(ErrorReply.newBuilder().setMessage(t.message ?: t.toString()))

    /** Worker threads for requests that take a while. */
    private val workers = java.util.concurrent.Executors.newCachedThreadPool { r -> Thread(r, "dd-link-work") }

    /** Run off the control thread; any failure becomes an ErrorReply instead of a crash (A7, A8). */
    private fun work(s: Session, req: Envelope, block: () -> Envelope.Builder) {
        workers.execute {
            val b = try {
                block()
            } catch (t: Throwable) {
                Log.w(TAG, "${req.bodyCase} failed: $t")
                errorReply(t)
            }
            reply(s, req, b)
        }
    }

    private fun dispatch(s: Session, env: Envelope) {
        when (env.bodyCase) {
            Envelope.BodyCase.PING -> reply(s, env, Envelope.newBuilder().setPong(Pong.newBuilder().setTs(env.ping.ts)))
            // L14: the desktop unpaired this phone; forget it here too and end the session.
            Envelope.BodyCase.UNPAIR -> {
                val fp = peers[s.socket]
                val app = applicationContext as DroidDeckApp
                if (fp != null) app.store.desktops().filter { it.fingerprint.equals(fp, ignoreCase = true) }.forEach { app.store.removeDesktop(it.id) }
                Log.i(TAG, "desktop ${s.name} unpaired this phone")
                if (fp != null) dropDesktop(fp)
            }
            Envelope.BodyCase.CLIPBOARD -> setClipboard(env.clipboard.text)
            Envelope.BodyCase.CLIPBOARD_REQUEST -> clipboardRequest(s, env)
            Envelope.BodyCase.VOLUME -> volume(env.volume)
            Envelope.BodyCase.CONTACTS_REQUEST -> work(s, env) { Envelope.newBuilder().setContactsReply(Contacts.read(this)) }
            // Off the control thread: a long copy or delete must not stop pings (FT6, old A8).
            Envelope.BodyCase.FILE_REQUEST -> work(s, env) { Envelope.newBuilder().setFileReply(FileOps.handle(this, env.fileRequest)) }
            Envelope.BodyCase.PHONE_COMMAND -> phoneCommand(env.phoneCommand)
            Envelope.BodyCase.APPS_REQUEST -> work(s, env) { Envelope.newBuilder().setAppsReply(Apps.list(this, env.appsRequest)) }
            // No remote control of any kind (D4): mirroring is view only.
            else -> {}
        }
    }

    // ---------- clipboard ----------

    private fun setClipboard(text: String) {
        // Empty text (e.g. an image-only clip on the desktop) leaves the phone's clipboard alone.
        if (text.isEmpty()) return
        // A huge clip can exceed Android's binder limit and crash the app (A7).
        if (text.length > CLIP_MAX_CHARS) {
            Log.w(TAG, "desktop clip of ${text.length} chars ignored (limit $CLIP_MAX_CHARS)")
            app.notifyText(getString(R.string.app_name), getString(R.string.clip_too_large))
            return
        }
        main.post {
            runCatching {
                val cm = getSystemService(ClipboardManager::class.java)
                cm.setPrimaryClip(ClipData.newPlainText("DroidDeck", text))
            }.onFailure { Log.w(TAG, "set clipboard: $it") }
        }
    }

    /** Manual Pull from a desktop without adb. Android only lets an app read the
     *  clipboard while it is in front, so the user taps a notification that opens
     *  ClipboardActivity, which sends it. */
    private fun clipboardRequest(s: Session, req: Envelope) {
        val locked = getSystemService(android.app.KeyguardManager::class.java).isKeyguardLocked
        val msg = if (locked) {
            getString(R.string.clip_unlock_first)
        } else {
            val i = Intent(this, ClipboardActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            app.notifyIntent(getString(R.string.clip_tap_to_send), getString(R.string.clip_tap_to_send_desc), i)
            getString(R.string.clip_tap_notification)
        }
        reply(s, req, Envelope.newBuilder().setError(ErrorReply.newBuilder().setMessage(msg)))
    }

    // ---------- battery ----------

    private var lastBattery: Pair<Int, Boolean>? = null

    private val batteryReceiver = object : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) {
            val env = batteryEnvelope(i) ?: return
            val key = env.battery.level to env.battery.charging
            if (key != lastBattery) {
                lastBattery = key
                broadcast(env)
            }
        }
    }

    private fun batteryEnvelope(i: Intent? = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))): Envelope? {
        i ?: return null
        val level = i.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = i.getIntExtra(BatteryManager.EXTRA_SCALE, 100)
        val status = i.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
        val temp = i.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) / 10f
        if (level < 0) return null
        val pct = if (scale > 0) level * 100 / scale else level
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING || status == BatteryManager.BATTERY_STATUS_FULL
        return Envelope.newBuilder().setBattery(Battery.newBuilder().setLevel(pct).setCharging(charging).setTemperatureC(temp)).build()
    }

    // ---------- volume & phone commands ----------

    private fun volume(v: VolumeCommand) {
        val am = getSystemService(AudioManager::class.java)
        val stream = when (v.stream) {
            VolumeCommand.Stream.RING -> AudioManager.STREAM_RING
            VolumeCommand.Stream.NOTIFICATION -> AudioManager.STREAM_NOTIFICATION
            VolumeCommand.Stream.ALARM -> AudioManager.STREAM_ALARM
            VolumeCommand.Stream.CALL -> AudioManager.STREAM_VOICE_CALL
            else -> AudioManager.STREAM_MUSIC
        }
        when {
            v.mute -> am.adjustStreamVolume(stream, AudioManager.ADJUST_TOGGLE_MUTE, AudioManager.FLAG_SHOW_UI)
            v.level >= 0 -> am.setStreamVolume(stream, v.level.coerceAtMost(am.getStreamMaxVolume(stream)), AudioManager.FLAG_SHOW_UI)
            else -> am.adjustStreamVolume(stream, if (v.delta > 0) AudioManager.ADJUST_RAISE else AudioManager.ADJUST_LOWER, AudioManager.FLAG_SHOW_UI)
        }
    }

    private fun phoneCommand(c: PhoneCommand) {
        when (c.kind) {
            PhoneCommand.Kind.FIND_PHONE -> FindPhone.start(this)
            PhoneCommand.Kind.OPEN_URL -> main.post { openUrl(c.arg) }
            PhoneCommand.Kind.SHOW_TEXT -> app.notifyText(getString(R.string.app_name), c.arg)
            else -> {}
        }
    }

    private fun openUrl(url: String) {
        val view = Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        // No "display over other apps" (D4): the user taps the notification.
        app.notifyIntent(getString(R.string.open_link), url, view)
    }

    fun scan(path: String) {
        MediaScannerConnection.scanFile(this, arrayOf(path), null, null)
    }
}

/** File operations for Wi-Fi file access. Needs "All files access". */
object FileOps {
    /** Volume roots and the folders above them: never deleted, replaced or moved (C1, A5). */
    fun isRoot(f: File): Boolean {
        val segs = f.canonicalPath.lowercase().split('/').filter { it.isNotEmpty() }
        return when {
            segs.isEmpty() -> true
            segs.size == 1 && segs[0] in setOf("sdcard", "storage", "mnt", "data") -> true
            segs[0] == "storage" && segs.size == 2 -> true
            segs.size == 3 && segs[0] == "storage" && (segs[1] == "emulated" || (segs[1] == "self" && segs[2] == "primary")) -> true
            segs[0] == "mnt" && segs.size <= 3 -> true
            else -> false
        }
    }

    private fun sameOrAncestor(a: File, b: File): Boolean {
        val x = a.canonicalPath.lowercase().trimEnd('/')
        val y = b.canonicalPath.lowercase().trimEnd('/')
        return x == y || x.isEmpty() || y.startsWith("$x/")
    }

    private fun caseOnly(a: File, b: File) = a.absolutePath != b.absolutePath && a.absolutePath.equals(b.absolutePath, ignoreCase = true)

    /** Refuse moves onto a root, onto the item itself or a folder above it, or into itself. */
    private fun checkMove(from: File, to: File) {
        if (isRoot(from) || isRoot(to)) throw java.io.IOException("refusing to move, replace or copy onto a storage root")
        if (caseOnly(from, to)) return
        if (sameOrAncestor(to, from)) throw java.io.IOException("${to.path} is the item itself or a folder that contains it")
        if (sameOrAncestor(from, to)) throw java.io.IOException("cannot put ${from.path} inside itself")
    }

    private fun aside(f: File) = File(f.parentFile, ".${f.name}.droiddeck-old-${System.nanoTime()}")

    /** Rename, also when only the letter case changes (shared storage ignores case). */
    private fun renameSafe(from: File, to: File) {
        if (caseOnly(from, to)) {
            val tmp = aside(from)
            if (!from.renameTo(tmp)) throw java.io.IOException("rename failed")
            if (!tmp.renameTo(to)) { tmp.renameTo(from); throw java.io.IOException("rename failed") }
            return
        }
        if (to.exists()) throw java.io.IOException("${to.path} already exists")
        if (!from.renameTo(to)) {
            // Another volume (SD card ↔ internal): copy, then delete the original (FM5).
            copyKeepingDates(from, to)
            if (!from.deleteRecursively()) throw java.io.IOException("moved, but could not remove ${from.path}")
        }
    }

    /** Replace `to` with `from` without deleting it first: a file replaces a file
     *  atomically; anything else moves the old item aside until the move worked. */
    fun moveReplace(from: File, to: File) {
        checkMove(from, to)
        when {
            caseOnly(from, to) -> renameSafe(from, to)
            !to.exists() -> if (!from.renameTo(to)) throw java.io.IOException("move failed")
            to.isFile && from.isFile -> java.nio.file.Files.move(from.toPath(), to.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING, java.nio.file.StandardCopyOption.ATOMIC_MOVE)
            else -> {
                val old = aside(to)
                if (!to.renameTo(old)) throw java.io.IOException("move failed")
                if (!from.renameTo(to)) { old.renameTo(to); throw java.io.IOException("move failed") }
                old.deleteRecursively()
            }
        }
    }

    /** Copy keeping dates (FT4). */
    private fun copyKeepingDates(from: File, to: File) {
        checkMove(from, to)
        if (to.exists()) throw java.io.IOException("${to.path} already exists")
        from.copyRecursively(to, overwrite = false)
        from.walkTopDown().forEach { src ->
            val dst = File(to, src.relativeTo(from).path)
            if (src.isFile || src == from) dst.setLastModified(src.lastModified())
        }
        from.walkBottomUp().filter { it.isDirectory }.forEach { File(to, it.relativeTo(from).path).setLastModified(it.lastModified()) }
    }

    private fun entry(f: File): FileEntry = FileEntry.newBuilder()
        .setName(f.name).setPath(f.absolutePath).setIsDir(f.isDirectory)
        .setSize(if (f.isDirectory) 0 else f.length()).setMtime(f.lastModified() / 1000).build()

    fun handle(svc: LinkService, r: FileRequest): FileReply {
        val b = FileReply.newBuilder().setOk(true)
        try {
            val f = File(r.path)
            when (r.op) {
                FileRequest.Op.LIST -> {
                    val kids = f.listFiles() ?: throw java.io.IOException("${r.path}: No such file or directory (or All files access not granted)")
                    kids.forEach { b.addEntries(entry(it)) }
                }
                FileRequest.Op.STAT -> if (f.exists()) b.setExists(true).addEntries(entry(f)) else b.setExists(false)
                FileRequest.Op.MKDIR -> if (!f.isDirectory && !f.mkdirs()) throw java.io.IOException("cannot create ${r.path}")
                FileRequest.Op.RENAME -> {
                    val to = File(r.to)
                    checkMove(f, to)
                    renameSafe(f, to)
                    svc.scan(r.path); svc.scan(r.to)
                }
                FileRequest.Op.MOVE_REPLACE -> {
                    moveReplace(f, File(r.to))
                    svc.scan(r.to)
                }
                FileRequest.Op.COPY -> {
                    copyKeepingDates(f, File(r.to))
                    svc.scan(r.to)
                }
                FileRequest.Op.DELETE -> {
                    if (isRoot(f)) throw java.io.IOException("refusing to delete a storage root")
                    if (!f.deleteRecursively()) throw java.io.IOException("delete failed")
                    svc.scan(r.path)
                }
                FileRequest.Op.SCAN -> svc.scan(r.path)
                // Protocol 2: names containing the query, any case (desktop Files search).
                FileRequest.Op.SEARCH -> {
                    val q = r.query.lowercase()
                    val limit = if (r.limit > 0) r.limit else 2000
                    val deadline = System.currentTimeMillis() + 60_000
                    f.walkTopDown()
                        .onEnter { d ->
                            val p = d.absolutePath
                            !p.endsWith("/Android/data") && !p.endsWith("/Android/obb") && d.name != ".thumbnails" &&
                                System.currentTimeMillis() < deadline
                        }
                        .filter { it != f && it.name.lowercase().contains(q) }
                        .take(limit)
                        .forEach { b.addEntries(entry(it)) }
                }
                FileRequest.Op.VOLUMES -> {
                    val sm = svc.getSystemService(StorageManager::class.java)
                    for (v in sm.storageVolumes) {
                        val dir = v.directory ?: continue
                        val st = runCatching { StatFs(dir.absolutePath) }.getOrNull()
                        // size = total bytes, mtime = free bytes (see core ffi volumes()).
                        b.addEntries(
                            FileEntry.newBuilder().setName(if (v.isPrimary) "internal" else (v.uuid ?: dir.name)).setPath(dir.absolutePath).setIsDir(true)
                                .setSize(st?.totalBytes ?: 0).setMtime(st?.availableBytes ?: 0).build()
                        )
                    }
                }
                else -> {}
            }
        } catch (e: Exception) {
            b.setOk(false).setError(e.message ?: e.toString())
        }
        return b.build()
    }
}

private fun LinkService.bulk(sock: SSLSocket, input: DataInputStream, open: BulkOpen) {
    val out = DataOutputStream(BufferedOutputStream(sock.outputStream, 256 * 1024))
    val f = File(open.path)
    try {
        if (open.op == BulkOpen.Op.READ) {
            if (!f.isFile) {
                Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(false).setError("${open.path}: No such file")).build())
                return
            }
            Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(true).setSize(f.length())).build())
            FileInputStream(f).use { it.copyTo(out, 256 * 1024) }
            out.flush()
        } else {
            if (FileOps.isRoot(f) || f.isDirectory) throw java.io.IOException("${open.path} is a folder")
            f.parentFile?.mkdirs()
            val tmp = File(f.parentFile, ".${f.name}.droiddeck-part")
            try {
                var left = open.size
                val buf = ByteArray(256 * 1024)
                FileOutputStream(tmp).use { fo ->
                    while (left > 0) {
                        val n = input.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
                        if (n < 0) throw java.io.IOException("stream ended early")
                        fo.write(buf, 0, n)
                        left -= n
                    }
                    fo.fd.sync()
                }
                if (open.mtime > 0) tmp.setLastModified(open.mtime * 1000)
                // Replace in one step: the old file stays until the new one is complete (C2).
                java.nio.file.Files.move(tmp.toPath(), f.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING, java.nio.file.StandardCopyOption.ATOMIC_MOVE)
            } catch (e: Exception) {
                tmp.delete()
                throw e
            }
            scan(f.absolutePath)
            Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(true)).build())
        }
        // Wait for the desktop to close.
        runCatching { sock.soTimeout = 5000; input.read() }
    } catch (e: Exception) {
        runCatching { Frames.write(out, Envelope.newBuilder().setFileReply(FileReply.newBuilder().setOk(false).setError(e.message ?: "error")).build()) }
    } finally {
        runCatching { sock.close() }
    }
}

/** Contacts → protobuf list + vCard 3.0. Needs READ_CONTACTS. */
object Contacts {
    fun read(ctx: Context): ContactsReply {
        val reply = ContactsReply.newBuilder()
        if (ctx.checkSelfPermission(android.Manifest.permission.READ_CONTACTS) != PackageManager.PERMISSION_GRANTED) return reply.setNoPermission(true).build()
        data class C(var name: String = "", val phones: MutableList<String> = mutableListOf(), val emails: MutableList<String> = mutableListOf(), var org: String = "")
        val map = LinkedHashMap<Long, C>()
        val proj = arrayOf(ContactsContract.Data.CONTACT_ID, ContactsContract.Data.MIMETYPE, ContactsContract.Data.DATA1, ContactsContract.Contacts.DISPLAY_NAME)
        ctx.contentResolver.query(ContactsContract.Data.CONTENT_URI, proj, null, null, ContactsContract.Contacts.DISPLAY_NAME + " ASC")?.use { c ->
            while (c.moveToNext()) {
                val id = c.getLong(0)
                val mime = c.getString(1) ?: continue
                val data = c.getString(2) ?: ""
                val entry = map.getOrPut(id) { C(name = c.getString(3) ?: "") }
                when (mime) {
                    ContactsContract.CommonDataKinds.Phone.CONTENT_ITEM_TYPE -> if (data.isNotBlank() && data !in entry.phones) entry.phones += data
                    ContactsContract.CommonDataKinds.Email.CONTENT_ITEM_TYPE -> if (data.isNotBlank() && data !in entry.emails) entry.emails += data
                    ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE -> entry.org = data
                }
            }
        }
        val vcf = StringBuilder()
        fun esc(s: String) = s.replace("\\", "\\\\").replace(",", "\\,").replace(";", "\\;").replace("\n", "\\n")
        for (c in map.values.filter { it.name.isNotBlank() || it.phones.isNotEmpty() }) {
            reply.addContacts(Contact.newBuilder().setName(c.name).addAllPhones(c.phones).addAllEmails(c.emails).setOrganization(c.org))
            vcf.append("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:").append(esc(c.name)).append("\r\nN:").append(esc(c.name)).append(";;;;\r\n")
            c.phones.forEach { vcf.append("TEL;TYPE=CELL:").append(esc(it)).append("\r\n") }
            c.emails.forEach { vcf.append("EMAIL:").append(esc(it)).append("\r\n") }
            if (c.org.isNotBlank()) vcf.append("ORG:").append(esc(c.org)).append("\r\n")
            vcf.append("END:VCARD\r\n")
        }
        // Android's own export keeps names, all number types, addresses, birthdays,
        // notes, websites and photos; the simple cards above are only a fallback.
        val full = runCatching { systemVcards(ctx) }.getOrNull()
        return reply.setVcard(if (!full.isNullOrBlank()) full else vcf.toString()).build()
    }

    /** All contacts as vCards from the contacts provider, in batches of lookup keys. */
    private fun systemVcards(ctx: Context): String {
        val keys = mutableListOf<String>()
        ctx.contentResolver.query(ContactsContract.Contacts.CONTENT_URI, arrayOf(ContactsContract.Contacts.LOOKUP_KEY), null, null, ContactsContract.Contacts.DISPLAY_NAME + " ASC")?.use { c ->
            while (c.moveToNext()) c.getString(0)?.let { keys += it }
        }
        val out = StringBuilder()
        for (batch in keys.chunked(100)) {
            val uri = android.net.Uri.withAppendedPath(ContactsContract.Contacts.CONTENT_MULTI_VCARD_URI, android.net.Uri.encode(batch.joinToString(":")))
            ctx.contentResolver.openAssetFileDescriptor(uri, "r")?.use { fd ->
                fd.createInputStream().use { out.append(String(it.readBytes(), Charsets.UTF_8)) }
            }
        }
        return out.toString()
    }
}

/** Installed apps with names and icons (needs QUERY_ALL_PACKAGES). */
object Apps {
    private val iconCache = java.util.concurrent.ConcurrentHashMap<String, ByteArray>()

    fun list(ctx: Context, req: AppsRequest): AppsReply {
        val pm = ctx.packageManager
        val reply = AppsReply.newBuilder()
        for (p in pm.getInstalledPackages(0)) {
            val ai = p.applicationInfo ?: continue
            val system = ai.flags and android.content.pm.ApplicationInfo.FLAG_SYSTEM != 0
            if (system && !req.includeSystem) continue
            val b = AppEntry.newBuilder()
                .setPackage(p.packageName)
                .setLabel(runCatching { pm.getApplicationLabel(ai).toString() }.getOrDefault(p.packageName))
                .setVersionName(p.versionName ?: "")
                .setVersionCode(p.longVersionCode)
                .setSystem(system)
            if (req.icons) {
                val png = iconCache.getOrPut(p.packageName) {
                    runCatching { drawableToPng(pm.getApplicationIcon(ai), 64) }.getOrDefault(ByteArray(0))
                }
                b.setIconPng(com.google.protobuf.ByteString.copyFrom(png))
            }
            reply.addApps(b)
        }
        return reply.build()
    }
}

object BuildConfigInfo {
    fun versionName(ctx: Context): String = runCatching { ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName ?: "" }.getOrDefault("")
}
