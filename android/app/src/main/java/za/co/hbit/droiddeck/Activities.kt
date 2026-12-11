package za.co.hbit.droiddeck

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.app.PendingIntent
import android.content.ClipboardManager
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
import androidx.activity.compose.BackHandler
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Phone
import androidx.compose.material.icons.filled.Settings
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
import za.co.hbit.about.AboutScreen
import za.co.hbit.about.AppPage
import za.co.hbit.droiddeck.link.Desktop
import za.co.hbit.droiddeck.link.Frames
import za.co.hbit.droiddeck.link.Identity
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

/** [required] permissions count towards the red "needs attention" card; the others are optional features. */
private data class Perm(val title: Int, val desc: Int, val granted: Boolean, val required: Boolean = true, val action: (() -> Unit)?)

private enum class Screen { HOME, SETTINGS, PERMISSIONS, DETAILS, ABOUT }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MainScreen() {
    val ctx = LocalContext.current as ComponentActivity
    var tick by remember { mutableIntStateOf(0) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) tick++ }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    val askPerm = androidx.activity.compose.rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { tick++ }
    var screen by remember { mutableStateOf(Screen.HOME) }
    BackHandler(enabled = screen != Screen.HOME) {
        screen = if (screen == Screen.SETTINGS) Screen.HOME else Screen.SETTINGS
    }
    // Re-check every permission whenever the app resumes (e.g. back from a Settings page),
    // a runtime permission dialog closes, or the screen changes. Keying on tick/screen makes
    // the read explicit; a bare `tick` statement is not a reliable recomposition trigger.
    val perms = remember(tick, screen) { permissions(ctx) { askPerm.launch(it) } }
    val title = when (screen) {
        Screen.HOME -> stringResource(R.string.app_name)
        Screen.SETTINGS -> stringResource(R.string.settings)
        Screen.PERMISSIONS -> stringResource(R.string.permissions)
        Screen.DETAILS -> stringResource(R.string.phone_details)
        Screen.ABOUT -> stringResource(R.string.about)
    }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title) },
                navigationIcon = {
                    if (screen != Screen.HOME) {
                        IconButton(onClick = { screen = if (screen == Screen.SETTINGS) Screen.HOME else Screen.SETTINGS }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = stringResource(R.string.back))
                        }
                    }
                },
                actions = {
                    if (screen == Screen.HOME) {
                        IconButton(onClick = { screen = Screen.SETTINGS }) {
                            Icon(Icons.Filled.Settings, contentDescription = stringResource(R.string.settings))
                        }
                    }
                },
            )
        },
    ) { padding ->
        // The shared About page (AboutKit) scrolls itself and pins its own bottom bar.
        if (screen == Screen.ABOUT) {
            Box(Modifier.fillMaxSize().padding(padding)) {
                AboutScreen(AppPage.about, onMessage = { Toast.makeText(ctx, it, Toast.LENGTH_SHORT).show() })
            }
            return@Scaffold
        }
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            when (screen) {
                Screen.HOME -> HomeContent(tick, perms.count { it.required && !it.granted }, { tick++ }) { screen = Screen.PERMISSIONS }
                Screen.SETTINGS -> SettingsContent(perms.count { it.required && !it.granted }) { screen = it }
                Screen.PERMISSIONS -> PermissionsContent(perms)
                Screen.DETAILS -> DetailsContent()
                Screen.ABOUT -> Unit
            }
        }
    }
}

private fun permissions(ctx: ComponentActivity, ask: (String) -> Unit): List<Perm> = listOf(
    Perm(R.string.perm_files, R.string.perm_files_desc, Environment.isExternalStorageManager()) {
        ctx.startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}")))
    },
    Perm(R.string.perm_contacts, R.string.perm_contacts_desc, granted(ctx, Manifest.permission.READ_CONTACTS), required = false) {
        ask(Manifest.permission.READ_CONTACTS)
    },
    Perm(R.string.perm_post, R.string.perm_post_desc, granted(ctx, Manifest.permission.POST_NOTIFICATIONS)) {
        ask(Manifest.permission.POST_NOTIFICATIONS)
    },
    Perm(R.string.perm_battery, R.string.perm_battery_desc, ctx.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(ctx.packageName)) {
        @Suppress("BatteryLife")
        ctx.startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${ctx.packageName}")))
    },
    Perm(R.string.perm_installs, R.string.perm_installs_desc, ctx.packageManager.canRequestPackageInstalls(), required = false) {
        ctx.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${ctx.packageName}")))
    },
)

@Composable
private fun HomeContent(tick: Int, missing: Int, changed: () -> Unit, openPermissions: () -> Unit) {
    val ctx = LocalContext.current
    val app = ctx.applicationContext as DroidDeckApp
    val desktops = remember(tick) { app.store.desktops() }
    // DV13: the link state changes while this screen is open.
    var connected by remember(tick) { mutableStateOf(LinkService.connectedNames()) }
    LaunchedEffect(tick) {
        while (true) {
            kotlinx.coroutines.delay(3000)
            connected = LinkService.connectedNames()
        }
    }
    var removing by remember { mutableStateOf<String?>(null) }
    desktops.firstOrNull { it.id == removing }?.let { d ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(stringResource(R.string.remove_desktop_title, d.name)) },
            text = { Text(stringResource(R.string.remove_desktop_body)) },
            confirmButton = { TextButton(onClick = { app.store.removeDesktop(d.id); LinkService.dropDesktop(d.fingerprint); removing = null; changed() }) { Text(stringResource(R.string.remove)) } },
            dismissButton = { TextButton(onClick = { removing = null }) { Text(stringResource(android.R.string.cancel)) } },
        )
    }
    Text(
        if (connected.isEmpty()) stringResource(R.string.service_running) else stringResource(R.string.service_connected, connected.distinct().joinToString()),
        color = MaterialTheme.colorScheme.primary,
    )
    // A1: the link key can't be read, or it changed since the desktops were paired.
    if (remember(tick) { Identity.keyMissing }) {
        WarningCard(stringResource(R.string.key_missing))
    }
    var keyChanged by remember(tick) { mutableStateOf(app.store.keyChanged) }
    if (keyChanged) {
        WarningCard(stringResource(R.string.key_changed)) {
            TextButton(onClick = { app.store.keyChanged = false; keyChanged = false }) { Text(stringResource(R.string.dismiss)) }
        }
    }
    if (missing > 0) {
        Card(onClick = openPermissions, modifier = Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer)) {
            Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Lock, contentDescription = null)
                Spacer(Modifier.width(12.dp))
                Text(pluralStringResource(R.plurals.perms_missing, missing, missing), Modifier.weight(1f))
                Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null)
            }
        }
    }
    Button(onClick = { ctx.startActivity(Intent(ctx, ScanActivity::class.java)) }, modifier = Modifier.fillMaxWidth()) { Text(stringResource(R.string.scan_qr)) }
    OutlinedButton(onClick = { ctx.startActivity(Intent(ctx, ClipboardActivity::class.java)) }, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.tile_send_clipboard))
    }
    OutlinedButton(onClick = { ctx.startActivity(Intent(ctx, za.co.hbit.droiddeck.agent.AgentActivity::class.java)) }, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.open_agent))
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
                TextButton(onClick = { removing = d.id }) { Text(stringResource(R.string.remove)) }
            }
        }
    }
}

@Composable
private fun WarningCard(text: String, action: @Composable () -> Unit = {}) {
    Card(modifier = Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer)) {
        Column(Modifier.padding(12.dp)) {
            Text(text, style = MaterialTheme.typography.bodyMedium)
            action()
        }
    }
}

@Composable
private fun SettingsContent(missing: Int, open: (Screen) -> Unit) {
    SettingsRow(Icons.Filled.Lock, stringResource(R.string.permissions),
        if (missing == 0) stringResource(R.string.perms_all_granted) else pluralStringResource(R.plurals.perms_missing, missing, missing)) { open(Screen.PERMISSIONS) }
    SettingsRow(Icons.Filled.Phone, stringResource(R.string.phone_details), stringResource(R.string.phone_details_summary)) { open(Screen.DETAILS) }
    SettingsRow(Icons.Filled.Info, stringResource(R.string.about), stringResource(R.string.about_summary, appVersion(LocalContext.current))) { open(Screen.ABOUT) }
}

@Composable
private fun SettingsRow(icon: androidx.compose.ui.graphics.vector.ImageVector, title: String, summary: String, onClick: () -> Unit) {
    Card(onClick = onClick, modifier = Modifier.fillMaxWidth()) {
        Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, contentDescription = null)
            Spacer(Modifier.width(16.dp))
            Column(Modifier.weight(1f)) {
                Text(title, style = MaterialTheme.typography.titleMedium)
                Text(summary, style = MaterialTheme.typography.bodySmall)
            }
            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null)
        }
    }
}

@Composable
private fun PermissionsContent(perms: List<Perm>) {
    Text(stringResource(R.string.permissions_intro), style = MaterialTheme.typography.bodyMedium)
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

private fun appVersion(ctx: android.content.Context): String {
    val info = ctx.packageManager.getPackageInfo(ctx.packageName, 0)
    return "${info.versionName} (${info.longVersionCode})"
}

/** What the old About screen showed about this phone's link; the app's story, changelog and licences are on About. */
@Composable
private fun DetailsContent() {
    val ctx = LocalContext.current
    val app = ctx.applicationContext as DroidDeckApp
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        androidx.compose.foundation.Image(
            painter = androidx.compose.ui.res.painterResource(R.mipmap.ic_launcher_foreground),
            contentDescription = null,
            modifier = Modifier.size(96.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(24.dp)),
        )
        Text(stringResource(R.string.app_name), style = MaterialTheme.typography.headlineSmall)
        Text(stringResource(R.string.version_label, appVersion(ctx)), style = MaterialTheme.typography.titleMedium)
    }
    Text(stringResource(R.string.about_text), style = MaterialTheme.typography.bodyMedium)
    @Composable fun row(k: String, v: String) {
        Column(Modifier.fillMaxWidth()) {
            Text(k, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(v, style = MaterialTheme.typography.bodyMedium, fontFamily = FontFamily.Monospace)
        }
    }
    row(stringResource(R.string.version), appVersion(ctx))
    row(stringResource(R.string.about_package), ctx.packageName)
    row(stringResource(R.string.about_device_id), app.store.deviceId)
    val fp = remember { runCatching { Identity.fingerprint.chunked(2).joinToString(":").uppercase() }.getOrNull() }
    row(stringResource(R.string.about_certificate), fp ?: stringResource(R.string.key_missing_short))
    row(stringResource(R.string.about_link), stringResource(R.string.about_link_value, LinkService.PORT, LinkService.PROTOCOL))
}

private fun granted(ctx: android.content.Context, p: String) = ContextCompat.checkSelfPermission(ctx, p) == PackageManager.PERMISSION_GRANTED

// ---------------------------------------------------------------- Pairing

/**
 * Only addresses a desktop on this network (or Tailscale, or a USB tunnel)
 * can have: loopback, private ranges, 100.64.0.0/10, link-local and IPv6 ULA.
 * A pairing code pointing anywhere else is refused (A2). Never does a DNS lookup.
 */
internal fun isLocalHost(h: String): Boolean {
    if (!android.net.InetAddresses.isNumericAddress(h)) return false
    val a = runCatching { android.net.InetAddresses.parseNumericAddress(h) }.getOrNull() ?: return false
    if (a.isLoopbackAddress || a.isLinkLocalAddress || a.isSiteLocalAddress) return true
    val b = a.address.map { it.toInt() and 0xff }
    return when (a) {
        is java.net.Inet4Address -> b[0] == 100 && b[1] in 64..127
        is java.net.Inet6Address -> (b[0] and 0xfe) == 0xfc
        else -> false
    }
}

/**
 * Handles droiddeck://pair?v=1&h=hosts&p=port&fp=sha256&t=token&n=name&id=desktop,
 * from the in-app QR scanner or started by the desktop over adb with an explicit
 * component. No browsable intent filter: a web page or another app's link can't
 * open it (A2).
 */
class PairActivity : Activity() {
    private var dialog: AlertDialog? = null
    /** Bumped for each code, so an older attempt can't close the screen of a newer one (A15). */
    @Volatile private var generation = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        show(intent)
    }

    /** singleTask: a second code (a new USB pairing, say) arrives here, not in onCreate (A15). */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        show(intent)
    }

    override fun onDestroy() {
        dialog?.dismiss()
        super.onDestroy()
    }

    private fun done(gen: Int) {
        if (gen == generation && !isFinishing) finish()
    }

    private fun show(intent: Intent?) {
        val gen = ++generation
        dialog?.dismiss()
        dialog = null
        val uri = intent?.data
        if (uri == null || uri.scheme != "droiddeck" || uri.host != "pair") {
            done(gen)
            return
        }
        val allHosts = (uri.getQueryParameter("h") ?: "").split(",").map { it.trim() }.filter { it.isNotBlank() }
        val hosts = allHosts.filter(::isLocalHost)
        val port = uri.getQueryParameter("p")?.toIntOrNull() ?: 0
        val fp = (uri.getQueryParameter("fp") ?: "").lowercase()
        val token = uri.getQueryParameter("t") ?: ""
        val name = uri.getQueryParameter("n")?.takeIf { it.isNotBlank() } ?: getString(R.string.pair_default_name)
        val desktopId = uri.getQueryParameter("id") ?: ""
        if (allHosts.isEmpty() || port !in 1..65535 || fp.length != 64 || token.isEmpty()) {
            Toast.makeText(this, getString(R.string.pair_failed, getString(R.string.pair_invalid_code)), Toast.LENGTH_LONG).show()
            done(gen)
            return
        }
        if (hosts.isEmpty()) {
            Toast.makeText(this, getString(R.string.pair_failed, getString(R.string.pair_not_local, allHosts.joinToString())), Toast.LENGTH_LONG).show()
            done(gen)
            return
        }
        val message = getString(R.string.pair_fingerprint, Identity.shortFingerprint(fp)) + "\n\n" +
            getString(R.string.pair_hosts, hosts.joinToString())
        dialog = AlertDialog.Builder(this)
            .setTitle(getString(R.string.pair_confirm, name))
            .setMessage(message)
            .setPositiveButton(R.string.pair) { _, _ -> pair(gen, hosts, port, fp, token, name, desktopId) }
            .setNegativeButton(R.string.cancel) { _, _ -> done(gen) }
            .setOnCancelListener { done(gen) }
            .show()
    }

    private fun pair(gen: Int, hosts: List<String>, port: Int, fp: String, token: String, name: String, desktopId: String) {
        val app = application as DroidDeckApp
        Thread {
            var error = getString(R.string.pair_unreachable)
            for (h in hosts) {
                var sock: SSLSocket? = null
                try {
                    val ctx = Identity.context { it.equals(fp, ignoreCase = true) }
                    sock = ctx.socketFactory.createSocket() as SSLSocket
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
                    if (reply.bodyCase == Envelope.BodyCase.PAIR_ACCEPT) {
                        val dn = reply.pairAccept.desktopName.ifEmpty { name }
                        app.store.addDesktop(Desktop(reply.pairAccept.desktopId.ifEmpty { desktopId }, dn, fp, System.currentTimeMillis()))
                        runOnUiThread {
                            Toast.makeText(this, getString(R.string.paired_ok, dn), Toast.LENGTH_LONG).show()
                            done(gen)
                        }
                        return@Thread
                    }
                    error = if (reply.bodyCase == Envelope.BodyCase.ERROR) reply.error.message else getString(R.string.pair_unexpected_reply)
                } catch (e: Exception) {
                    error = e.message ?: e.toString()
                } finally {
                    // Closed on every path, errors included (A15).
                    runCatching { sock?.close() }
                }
            }
            runOnUiThread {
                Toast.makeText(this, getString(R.string.pair_failed, error), Toast.LENGTH_LONG).show()
                done(gen)
            }
        }.start()
    }
}

/** QR scanner (CameraX + ML Kit) for the desktop's pairing code and Toolify's agent phone link. */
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
                        // Toolify's agent phone link (Agent screen → Link Toolify).
                        val agent = codes.firstNotNullOfOrNull { it.rawValue?.takeIf { s -> s.startsWith("droiddeck-agent:") } }
                        if (v != null && !done) {
                            done = true
                            startActivity(Intent(this, PairActivity::class.java).setData(Uri.parse(v)))
                            finish()
                        } else if (agent != null && !done) {
                            done = true
                            za.co.hbit.droiddeck.agent.ToolifyLink.begin(this, agent)
                            startActivity(Intent(this, za.co.hbit.droiddeck.agent.AgentActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT))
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
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private val giveUp = Runnable { if (!isFinishing) finish() }
    private var handled = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // If focus never comes (another window on top, say), don't stay around
        // as an invisible screen that blocks taps (A17).
        main.postDelayed(giveUp, 3000)
    }

    override fun onDestroy() {
        main.removeCallbacks(giveUp)
        super.onDestroy()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || handled) return
        handled = true
        main.removeCallbacks(giveUp)
        val cm = getSystemService(ClipboardManager::class.java)
        val clip = cm.primaryClip
        val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        val app = application as DroidDeckApp
        var sent = false
        var textOnly = false
        if (item != null) {
            // Text only (decision D1): images aren't sent.
            val mime = clip.description?.getMimeType(0) ?: ""
            if (item.uri != null && mime.startsWith("image/")) {
                textOnly = true
            } else {
                sent = app.sendClipboardText(item.coerceToText(this)?.toString() ?: "")
            }
        }
        if (intent?.getBooleanExtra("toast", true) != false) {
            val msg = when {
                textOnly -> R.string.clip_text_only
                sent -> R.string.sent
                else -> R.string.not_connected
            }
            Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
        }
        finish()
        overridePendingTransition(0, 0)
    }

}

/** "Send to desktop" in Android's text-selection menu (CB6). The system hands
 *  over the selected text, so no clipboard read is needed. */
class SendTextActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val text = intent?.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString() ?: ""
        val sent = (application as DroidDeckApp).sendClipboardText(text)
        Toast.makeText(this, if (sent) R.string.sent else R.string.not_connected, Toast.LENGTH_SHORT).show()
        finish()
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
