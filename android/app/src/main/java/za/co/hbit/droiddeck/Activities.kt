package za.co.hbit.droiddeck

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.app.PendingIntent
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PowerManager
import android.provider.OpenableColumns
import android.provider.Settings
import android.service.quicksettings.TileService
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.common.InputImage
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.net.InetSocketAddress
import java.util.concurrent.Executors
import javax.net.ssl.SSLSocket
import za.co.hbit.droiddeck.link.Desktop
import za.co.hbit.droiddeck.link.Frames
import za.co.hbit.droiddeck.link.Identity
import za.co.hbit.droiddeck.link.proto.ClipboardUpdate
import za.co.hbit.droiddeck.link.proto.Envelope
import za.co.hbit.droiddeck.link.proto.FileOffer
import za.co.hbit.droiddeck.link.proto.PairRequest

// ---------------------------------------------------------------- Main

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        LinkService.start(this)
        setContent { MaterialTheme { Surface(Modifier.fillMaxSize()) { MainScreen() } } }
    }
}

private data class Perm(val title: Int, val desc: Int, val granted: Boolean, val action: (() -> Unit)?)

@Composable
private fun MainScreen() {
    val ctx = LocalContext.current as ComponentActivity
    val app = ctx.application as DroidDeckApp
    var tick by remember { mutableIntStateOf(0) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) tick++ }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    val askPerm = androidx.activity.compose.rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { tick++ }

    @Suppress("UNUSED_EXPRESSION") tick
    val perms = listOf(
        Perm(R.string.perm_notifications, R.string.perm_notifications_desc, notificationAccess(ctx)) {
            ctx.startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
        },
        Perm(R.string.perm_restricted, R.string.perm_restricted_desc, notificationAccess(ctx)) {
            ctx.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${ctx.packageName}")))
        },
        Perm(R.string.perm_files, R.string.perm_files_desc, Environment.isExternalStorageManager()) {
            ctx.startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}")))
        },
        Perm(R.string.perm_contacts, R.string.perm_contacts_desc, granted(ctx, Manifest.permission.READ_CONTACTS)) {
            askPerm.launch(Manifest.permission.READ_CONTACTS)
        },
        Perm(R.string.perm_post, R.string.perm_post_desc, granted(ctx, Manifest.permission.POST_NOTIFICATIONS)) {
            askPerm.launch(Manifest.permission.POST_NOTIFICATIONS)
        },
        Perm(R.string.perm_battery, R.string.perm_battery_desc, ctx.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(ctx.packageName)) {
            @Suppress("BatteryLife")
            ctx.startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${ctx.packageName}")))
        },
        Perm(R.string.perm_control, R.string.perm_control_desc, ControlService.instance != null) {
            ctx.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        },
        Perm(R.string.perm_overlay, R.string.perm_overlay_desc, Settings.canDrawOverlays(ctx)) {
            ctx.startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:${ctx.packageName}")))
        },
    )
    val desktops = remember(tick) { app.store.desktops() }
    val connected = remember(tick) { LinkService.connectedNames() }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.app_name), style = MaterialTheme.typography.headlineMedium)
        Text(
            if (connected.isEmpty()) stringResource(R.string.service_running) else stringResource(R.string.service_connected, connected.distinct().joinToString()),
            color = MaterialTheme.colorScheme.primary
        )
        Text("Phone certificate ${Identity.shortFingerprint(Identity.fingerprint)}", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
        Button(onClick = { ctx.startActivity(Intent(ctx, ScanActivity::class.java)) }, modifier = Modifier.fillMaxWidth()) { Text(stringResource(R.string.scan_qr)) }
        OutlinedButton(onClick = { ctx.startActivity(Intent(ctx, ClipboardActivity::class.java)) }, modifier = Modifier.fillMaxWidth()) {
            Text(stringResource(R.string.tile_send_clipboard))
        }

        Text(stringResource(R.string.paired_desktops), style = MaterialTheme.typography.titleMedium)
        if (desktops.isEmpty()) Text(stringResource(R.string.no_desktops), style = MaterialTheme.typography.bodyMedium)
        desktops.forEach { d ->
            Card(Modifier.fillMaxWidth()) {
                Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(d.name, style = MaterialTheme.typography.titleSmall)
                        Text(Identity.shortFingerprint(d.fingerprint), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                    }
                    TextButton(onClick = { app.store.removeDesktop(d.id); tick++ }) { Text(stringResource(R.string.remove)) }
                }
            }
        }

        Text(stringResource(R.string.setup_title), style = MaterialTheme.typography.titleMedium)
        perms.forEach { p ->
            Card(Modifier.fillMaxWidth()) {
                Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(stringResource(p.title), style = MaterialTheme.typography.titleSmall)
                        Text(stringResource(p.desc), style = MaterialTheme.typography.bodySmall)
                    }
                    if (p.granted) Text(stringResource(R.string.granted), color = MaterialTheme.colorScheme.primary)
                    else if (p.action != null) Button(onClick = p.action) { Text(stringResource(R.string.grant)) }
                }
            }
        }
    }
}

private fun granted(ctx: android.content.Context, p: String) = ContextCompat.checkSelfPermission(ctx, p) == PackageManager.PERMISSION_GRANTED

private fun notificationAccess(ctx: android.content.Context): Boolean {
    val flat = Settings.Secure.getString(ctx.contentResolver, "enabled_notification_listeners") ?: return false
    val me = ComponentName(ctx, NotificationService::class.java).flattenToString()
    return flat.split(":").any { it == me }
}

// ---------------------------------------------------------------- Pairing

/** Handles droiddeck://pair?v=1&h=hosts&p=port&fp=sha256&t=token&n=name&id=desktop */
class PairActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val uri = intent?.data
        if (uri == null || uri.scheme != "droiddeck" || uri.host != "pair") {
            finish()
            return
        }
        val hosts = (uri.getQueryParameter("h") ?: "").split(",").filter { it.isNotBlank() }
        val port = uri.getQueryParameter("p")?.toIntOrNull() ?: 0
        val fp = (uri.getQueryParameter("fp") ?: "").lowercase()
        val token = uri.getQueryParameter("t") ?: ""
        val name = uri.getQueryParameter("n") ?: "Desktop"
        val desktopId = uri.getQueryParameter("id") ?: ""
        if (hosts.isEmpty() || port == 0 || fp.length != 64 || token.isEmpty()) {
            Toast.makeText(this, getString(R.string.pair_failed, "invalid code"), Toast.LENGTH_LONG).show()
            finish()
            return
        }
        AlertDialog.Builder(this)
            .setTitle(getString(R.string.pair_confirm, name))
            .setMessage(getString(R.string.pair_fingerprint, Identity.shortFingerprint(fp)))
            .setPositiveButton(R.string.pair) { _, _ -> pair(hosts, port, fp, token, name, desktopId) }
            .setNegativeButton(R.string.cancel) { _, _ -> finish() }
            .setOnCancelListener { finish() }
            .show()
    }

    private fun pair(hosts: List<String>, port: Int, fp: String, token: String, name: String, desktopId: String) {
        val app = application as DroidDeckApp
        Thread {
            var error = "unreachable"
            for (h in hosts) {
                try {
                    val ctx = Identity.context { it.equals(fp, ignoreCase = true) }
                    val sock = ctx.socketFactory.createSocket() as SSLSocket
                    sock.enabledProtocols = Identity.protocols
                    sock.connect(InetSocketAddress(h, port), 5000)
                    sock.soTimeout = 15000
                    sock.startHandshake()
                    val out = DataOutputStream(sock.outputStream)
                    val input = DataInputStream(sock.inputStream)
                    val svc = LinkService.instance
                    Frames.write(
                        out,
                        Envelope.newBuilder().setId(1).setPairRequest(
                            PairRequest.newBuilder().setToken(token).setDeviceId(app.store.deviceId)
                                .setName(svc?.deviceName() ?: Build.MODEL).setModel(Build.MODEL).setLinkPort(LinkService.PORT)
                        ).build()
                    )
                    val reply = Frames.read(input)
                    sock.close()
                    if (reply.bodyCase == Envelope.BodyCase.PAIR_ACCEPT) {
                        val dn = reply.pairAccept.desktopName.ifEmpty { name }
                        app.store.addDesktop(Desktop(reply.pairAccept.desktopId.ifEmpty { desktopId }, dn, fp, System.currentTimeMillis()))
                        runOnUiThread {
                            Toast.makeText(this, getString(R.string.paired_ok, dn), Toast.LENGTH_LONG).show()
                            finish()
                        }
                        return@Thread
                    }
                    error = if (reply.bodyCase == Envelope.BodyCase.ERROR) reply.error.message else "unexpected reply"
                } catch (e: Exception) {
                    error = e.message ?: e.toString()
                }
            }
            runOnUiThread {
                Toast.makeText(this, getString(R.string.pair_failed, error), Toast.LENGTH_LONG).show()
                finish()
            }
        }.start()
    }
}

/** QR scanner (CameraX + ML Kit) for the desktop's pairing code. */
class ScanActivity : ComponentActivity() {
    private val exec = Executors.newSingleThreadExecutor()
    @Volatile private var done = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val preview = PreviewView(this)
        setContentView(preview)
        val ask = registerForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> if (ok) startCamera(preview) else finish() }
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) startCamera(preview) else ask.launch(Manifest.permission.CAMERA)
    }

    @androidx.annotation.OptIn(androidx.camera.core.ExperimentalGetImage::class)
    private fun startCamera(view: PreviewView) {
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            val provider = future.get()
            val preview = Preview.Builder().build().also { it.surfaceProvider = view.surfaceProvider }
            val scanner = BarcodeScanning.getClient()
            val analysis = ImageAnalysis.Builder().setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST).build()
            analysis.setAnalyzer(exec) { proxy ->
                val img = proxy.image
                if (img == null || done) {
                    proxy.close()
                    return@setAnalyzer
                }
                scanner.process(InputImage.fromMediaImage(img, proxy.imageInfo.rotationDegrees))
                    .addOnSuccessListener { codes ->
                        val v = codes.firstNotNullOfOrNull { it.rawValue?.takeIf { s -> s.startsWith("droiddeck://pair") } }
                        if (v != null && !done) {
                            done = true
                            startActivity(Intent(this, PairActivity::class.java).setData(Uri.parse(v)))
                            finish()
                        }
                    }
                    .addOnCompleteListener { proxy.close() }
            }
            provider.unbindAll()
            provider.bindToLifecycle(this, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
        }, ContextCompat.getMainExecutor(this))
    }

    override fun onDestroy() {
        exec.shutdown()
        super.onDestroy()
    }
}

// ---------------------------------------------------------------- Clipboard & sharing

/** Invisible activity: reads the clipboard once it has focus and sends it to the desktop. */
class ClipboardActivity : Activity() {
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus) return
        val cm = getSystemService(ClipboardManager::class.java)
        val clip = cm.primaryClip
        val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        val app = application as DroidDeckApp
        var sent = false
        if (item != null) {
            val uri = item.uri
            val mime = clip.description?.getMimeType(0) ?: ""
            if (uri != null && mime.startsWith("image/")) {
                val bytes = runCatching { contentResolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull()
                if (bytes != null && bytes.size < 8 * 1024 * 1024) {
                    sent = LinkService.broadcast(
                        Envelope.newBuilder().setClipboard(ClipboardUpdate.newBuilder().setImagePng(com.google.protobuf.ByteString.copyFrom(bytes)).setTs(System.currentTimeMillis())).build()
                    )
                }
            } else {
                sent = app.sendClipboardText(item.coerceToText(this)?.toString() ?: "")
            }
        }
        if (intent?.getBooleanExtra("toast", true) != false) {
            Toast.makeText(this, if (sent) R.string.sent else R.string.not_connected, Toast.LENGTH_SHORT).show()
        }
        finish()
        overridePendingTransition(0, 0)
    }

}

/** Quick Settings tile "Send clipboard". */
class ClipboardTile : TileService() {
    override fun onClick() {
        val i = Intent(this, ClipboardActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 0, i, PendingIntent.FLAG_IMMUTABLE))
        } else {
            @Suppress("DEPRECATION", "StartActivityAndCollapseDeprecated")
            startActivityAndCollapse(i)
        }
    }
}

/** Share sheet target: text → desktop clipboard; files → desktop Downloads/DroidDeck. */
class ShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val app = application as DroidDeckApp
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)
        val uris: List<Uri> = when (intent.action) {
            Intent.ACTION_SEND_MULTIPLE -> intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java) ?: emptyList()
            else -> listOfNotNull(intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java))
        }
        Thread {
            var ok = false
            if (uris.isEmpty() && !text.isNullOrEmpty()) {
                ok = app.sendClipboardText(text)
            } else {
                val outbox = File(getExternalFilesDir(null), "outbox").apply { mkdirs() }
                // Old offers are only needed until the desktop pulls them.
                outbox.listFiles()?.filter { System.currentTimeMillis() - it.lastModified() > 24 * 3600 * 1000 }?.forEach { it.delete() }
                for (u in uris) {
                    val name = displayName(u)
                    val f = File(outbox, "${System.currentTimeMillis()}-$name")
                    runCatching { contentResolver.openInputStream(u)?.use { i -> f.outputStream().use { i.copyTo(it) } } }
                    if (!f.exists()) continue
                    val mime = contentResolver.getType(u) ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(f.extension) ?: "application/octet-stream"
                    ok = LinkService.broadcast(
                        Envelope.newBuilder().setFileOffer(FileOffer.newBuilder().setPath(f.absolutePath).setName(name).setSize(f.length()).setMime(mime)).build()
                    ) || ok
                }
            }
            runOnUiThread {
                Toast.makeText(this, if (ok) R.string.sent else R.string.not_connected, Toast.LENGTH_SHORT).show()
                finish()
            }
        }.start()
    }

    private fun displayName(u: Uri): String {
        contentResolver.query(u, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0)?.let { return it.replace('/', '_') }
        }
        return u.lastPathSegment?.substringAfterLast('/') ?: "shared"
    }
}
