package za.co.hbit.droiddeck.agent

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Path
import android.graphics.Point
import android.graphics.Rect
import android.hardware.display.DisplayManager
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.service.quicksettings.TileService
import android.view.Display
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction
import android.view.accessibility.AccessibilityWindowInfo
import java.io.ByteArrayOutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.math.max
import kotlin.math.roundToInt
import za.co.hbit.droiddeck.R

/** Thrown when an action can't be done; the message goes back to the agent as a tool error. */
class AgentError(message: String) : Exception(message)

/** One on-screen element the agent can see or act on. Bounds are real screen pixels. */
data class UiElement(
    val cls: String, val text: String?, val desc: String?, val hint: String?, val id: String?,
    val bounds: Rect, val flags: List<String>, val window: String,
)

data class Shot(val jpeg: ByteArray, val width: Int, val height: Int)

/**
 * DroidDeck's agent control (decision D6, 2026-12-04): the Accessibility service that lets the
 * on-phone agent read the screen and tap, swipe and type. It is off unless Hardus switches it on
 * (tile, DroidDeck home screen or Settings); while it is on, an ongoing notification says so and
 * offers "Turn off". The banking app only objects while this service is enabled (2026-11-22).
 * Nothing here listens on the network: the agent runs in this process (AgentRunner).
 */
class AgentService : AccessibilityService() {

    companion object {
        @Volatile
        var instance: AgentService? = null
            private set

        private const val CHANNEL = "agent_control"
        private const val NOTIFICATION_ID = 4701
        private const val RESULT_CHANNEL = "agent_result"
        private const val RESULT_ID = 4702
        private const val MAX_ELEMENTS = 350

        fun component(ctx: Context) = ComponentName(ctx, AgentService::class.java)

        /** True when the service is switched on in Android's accessibility settings. */
        fun isEnabled(ctx: Context): Boolean {
            val list = Settings.Secure.getString(ctx.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES) ?: return false
            val me = component(ctx)
            return list.split(':').any { ComponentName.unflattenFromString(it) == me }
        }

        /** DroidDeck can flip the switch itself only after `pm grant … WRITE_SECURE_SETTINGS` over adb. */
        fun canSwitchDirectly(ctx: Context) =
            ctx.checkSelfPermission(android.Manifest.permission.WRITE_SECURE_SETTINGS) == android.content.pm.PackageManager.PERMISSION_GRANTED

        /**
         * Turns agent control on. Returns false when Android's own settings page had to be opened
         * instead (no WRITE_SECURE_SETTINGS grant); the caller should then let the user flip it.
         */
        fun turnOn(ctx: Context): Boolean {
            if (isEnabled(ctx)) return true
            if (!canSwitchDirectly(ctx)) {
                openSettings(ctx)
                return false
            }
            val cr = ctx.contentResolver
            val current = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty()
            val parts = current.split(':').filter { it.isNotBlank() } + component(ctx).flattenToString()
            Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, parts.joinToString(":"))
            Settings.Secure.putInt(cr, Settings.Secure.ACCESSIBILITY_ENABLED, 1)
            return true
        }

        /** Turns agent control off, leaving every other accessibility service as it was. */
        fun turnOff(ctx: Context) {
            AgentRunner.stop()
            val svc = instance
            if (svc != null) {
                svc.disableSelf()
                return
            }
            if (canSwitchDirectly(ctx)) {
                val cr = ctx.contentResolver
                val me = component(ctx)
                val current = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty()
                val left = current.split(':').filter { it.isNotBlank() && ComponentName.unflattenFromString(it) != me }
                Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, left.joinToString(":"))
            } else if (isEnabled(ctx)) {
                openSettings(ctx)
            }
        }

        fun openSettings(ctx: Context) {
            val details = Intent("android.settings.ACCESSIBILITY_DETAILS_SETTINGS")
                .putExtra(Intent.EXTRA_COMPONENT_NAME, component(ctx).flattenToString())
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            try {
                ctx.startActivity(details)
            } catch (_: Exception) {
                ctx.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
        }

        private fun refreshTile(ctx: Context) {
            TileService.requestListeningState(ctx, ComponentName(ctx, AgentTile::class.java))
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private val shotExecutor = Executors.newSingleThreadExecutor()
    private val nodeLock = Any()
    private var lastNodes: List<AccessibilityNodeInfo> = emptyList()

    @Volatile private var lastEventAt = 0L
    @Volatile private var currentPackage: String? = null

    override fun onServiceConnected() {
        instance = this
        showNotification()
        refreshTile(this)
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        event ?: return
        lastEventAt = SystemClock.uptimeMillis()
        if (event.eventType == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) {
            event.packageName?.toString()?.let { currentPackage = it }
        }
    }

    override fun onInterrupt() {}

    override fun onUnbind(intent: Intent?): Boolean {
        shutdown()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        shutdown()
        super.onDestroy()
    }

    private fun shutdown() {
        // A replaced instance (Android rebinding the service) must not tear down the new one.
        if (instance !== this) return
        instance = null
        AgentRunner.stop()
        getSystemService(NotificationManager::class.java).cancel(NOTIFICATION_ID)
        refreshTile(this)
    }

    /** The ongoing notification: "Agent control is on", or the step the agent is on while it works. */
    fun showNotification(working: String? = null) {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, getString(R.string.agent_channel), NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(this, 0, Intent(this, AgentActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val b = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_agent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(open)
        if (working != null) {
            val stop = PendingIntent.getBroadcast(this, 1, Intent(this, AgentStopReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)
            b.setContentTitle(getString(R.string.agent_working))
                .setContentText(working)
                .setProgress(0, 0, true)
                .addAction(Notification.Action.Builder(null, getString(R.string.agent_stop), stop).build())
        } else {
            val off = PendingIntent.getBroadcast(this, 0, Intent(this, AgentOffReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)
            b.setContentTitle(getString(R.string.agent_notif_title))
                .setContentText(getString(R.string.agent_notif_text))
                .addAction(Notification.Action.Builder(null, getString(R.string.agent_turn_off), off).build())
        }
        try { nm.notify(NOTIFICATION_ID, b.build()) } catch (_: SecurityException) {}
    }

    /** A heads-up notification with the agent's answer; tapping it opens the agent screen. */
    fun showResult(title: String, text: String) {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(RESULT_CHANNEL, getString(R.string.agent_result_channel), NotificationManager.IMPORTANCE_HIGH))
        val open = PendingIntent.getActivity(this, 2, Intent(this, AgentActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val n = Notification.Builder(this, RESULT_CHANNEL)
            .setSmallIcon(R.drawable.ic_agent)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setAutoCancel(true)
            .setContentIntent(open)
            .build()
        try { nm.notify(RESULT_ID, n) } catch (_: SecurityException) {}
    }

    // ---------------------------------------------------------------- observe

    @Suppress("DEPRECATION")
    fun screenSize(): Point {
        val d = getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        return Point().also { d.getRealSize(it) }
    }

    fun foregroundApp(): String? = rootInActiveWindow?.packageName?.toString() ?: currentPackage

    fun keyboardOpen(): Boolean = windows.any { it.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD }

    /** Waits until the screen stops changing (no accessibility events for [quietMs]), at most [maxMs]. */
    fun waitForIdle(quietMs: Long = 250, maxMs: Long = 2500) {
        val start = SystemClock.uptimeMillis()
        Thread.sleep(120)
        while (SystemClock.uptimeMillis() - start < maxMs) {
            if (SystemClock.uptimeMillis() - lastEventAt >= quietMs) return
            Thread.sleep(50)
        }
    }

    /**
     * The elements on screen that matter to the agent: anything with text, a description, or
     * that can be tapped, typed into, scrolled or checked. Top-most windows first. The list
     * index is what tap/type/scroll take, valid until the next call.
     */
    fun readScreen(): List<UiElement> {
        val nodes = ArrayList<AccessibilityNodeInfo>()
        val out = ArrayList<UiElement>()
        val wins = windows
        val roots = if (wins.isNotEmpty()) {
            wins.sortedByDescending { it.layer }.mapNotNull { w -> w.root?.let { it to windowKind(w) } }
        } else listOfNotNull(rootInActiveWindow?.let { it to "app" })
        for ((root, kind) in roots) walk(root, kind, nodes, out)
        synchronized(nodeLock) { lastNodes = nodes }
        return out
    }

    private fun windowKind(w: AccessibilityWindowInfo) = when (w.type) {
        AccessibilityWindowInfo.TYPE_INPUT_METHOD -> "keyboard"
        AccessibilityWindowInfo.TYPE_SYSTEM -> "system"
        AccessibilityWindowInfo.TYPE_ACCESSIBILITY_OVERLAY -> "overlay"
        else -> "app"
    }

    private fun walk(node: AccessibilityNodeInfo, kind: String, nodes: MutableList<AccessibilityNodeInfo>, out: MutableList<UiElement>) {
        if (nodes.size >= MAX_ELEMENTS || !node.isVisibleToUser) return
        val text = node.text?.toString()?.trim()?.takeIf { it.isNotEmpty() }
        val desc = node.contentDescription?.toString()?.trim()?.takeIf { it.isNotEmpty() }
        val hint = node.hintText?.toString()?.trim()?.takeIf { it.isNotEmpty() && it != text }
        if (text != null || desc != null || node.isClickable || node.isLongClickable || node.isEditable || node.isScrollable || node.isCheckable) {
            val r = Rect().also { node.getBoundsInScreen(it) }
            if (r.width() > 0 && r.height() > 0) {
                val flags = buildList {
                    if (node.isClickable) add("click")
                    if (node.isLongClickable) add("longclick")
                    if (node.isEditable) add("edit")
                    if (node.isScrollable) add("scroll")
                    if (node.isCheckable) add(if (node.isChecked) "checked" else "unchecked")
                    if (node.isFocused) add("focused")
                    if (node.isSelected) add("selected")
                    if (!node.isEnabled) add("disabled")
                    if (node.isPassword) add("password")
                }
                out.add(UiElement(
                    cls = node.className?.toString()?.substringAfterLast('.') ?: "View",
                    text = text?.take(300),
                    desc = desc?.takeIf { it != text }?.take(300),
                    hint = hint?.take(100),
                    id = node.viewIdResourceName?.substringAfter(":id/"),
                    bounds = r, flags = flags, window = kind,
                ))
                nodes.add(node)
            }
        }
        for (i in 0 until node.childCount) node.getChild(i)?.let { walk(it, kind, nodes, out) }
    }

    fun screenshot(scale: Float, quality: Int = 70): Shot {
        var lastError = 0
        repeat(4) { attempt ->
            val latch = CountDownLatch(1)
            var result: ScreenshotResult? = null
            takeScreenshot(Display.DEFAULT_DISPLAY, shotExecutor, object : TakeScreenshotCallback {
                override fun onSuccess(r: ScreenshotResult) { result = r; latch.countDown() }
                override fun onFailure(code: Int) { lastError = code; latch.countDown() }
            })
            latch.await(5, TimeUnit.SECONDS)
            result?.let { return encode(it, scale, quality) }
            if (lastError != ERROR_TAKE_SCREENSHOT_INTERVAL_TIME_SHORT) return@repeat
            Thread.sleep(350L + attempt * 300L) // Android allows about one per second
        }
        throw AgentError(
            if (lastError == ERROR_TAKE_SCREENSHOT_SECURE_WINDOW) "This app blocks screenshots (secure screen); use the element list."
            else "Screenshot failed (code $lastError)."
        )
    }

    private fun encode(r: ScreenshotResult, scale: Float, quality: Int): Shot {
        val buffer = r.hardwareBuffer
        val hw = Bitmap.wrapHardwareBuffer(buffer, r.colorSpace) ?: throw AgentError("Could not read the screenshot.")
        val sw = hw.copy(Bitmap.Config.ARGB_8888, false)
        hw.recycle(); buffer.close()
        val w = max(1, (sw.width * scale).roundToInt())
        val h = max(1, (sw.height * scale).roundToInt())
        val scaled = Bitmap.createScaledBitmap(sw, w, h, true)
        val bytes = ByteArrayOutputStream().also { scaled.compress(Bitmap.CompressFormat.JPEG, quality, it) }.toByteArray()
        if (scaled !== sw) scaled.recycle()
        sw.recycle()
        return Shot(bytes, w, h)
    }

    // ---------------------------------------------------------------- act

    private fun node(index: Int): AccessibilityNodeInfo {
        val n = synchronized(nodeLock) { lastNodes.getOrNull(index) } ?: throw AgentError("Element $index is not on the current screen.")
        if (!n.refresh()) throw AgentError("Element $index is gone; look at the new screen.")
        return n
    }

    private fun center(n: AccessibilityNodeInfo): Pair<Float, Float> {
        val r = Rect().also { n.getBoundsInScreen(it) }
        return r.exactCenterX() to r.exactCenterY()
    }

    private fun gesture(path: Path, durationMs: Long): Boolean {
        val latch = CountDownLatch(1)
        var done = false
        val sent = dispatchGesture(
            GestureDescription.Builder().addStroke(GestureDescription.StrokeDescription(path, 0, durationMs.coerceIn(1, 10_000))).build(),
            object : GestureResultCallback() {
                override fun onCompleted(g: GestureDescription?) { done = true; latch.countDown() }
                override fun onCancelled(g: GestureDescription?) { latch.countDown() }
            },
            main,
        )
        if (!sent) return false
        latch.await(durationMs + 3000, TimeUnit.MILLISECONDS)
        return done
    }

    private fun press(x: Float, y: Float, ms: Long) {
        if (!gesture(Path().apply { moveTo(x, y) }, ms)) throw AgentError("The touch was not delivered.")
    }

    fun tap(element: Int?, x: Float?, y: Float?) {
        if (element != null) {
            val n = node(element)
            if (n.isClickable && n.performAction(AccessibilityNodeInfo.ACTION_CLICK)) return
            val (cx, cy) = center(n)
            press(cx, cy, 60)
            return
        }
        if (x == null || y == null) throw AgentError("Give an element or both x and y.")
        press(x, y, 60)
    }

    fun longPress(element: Int?, x: Float?, y: Float?, ms: Long = 800) {
        val (px, py) = if (element != null) center(node(element)) else
            (x ?: throw AgentError("Give an element or both x and y.")) to (y ?: throw AgentError("Give an element or both x and y."))
        press(px, py, ms)
    }

    fun swipe(x1: Float, y1: Float, x2: Float, y2: Float, ms: Long = 300) {
        if (!gesture(Path().apply { moveTo(x1, y1); lineTo(x2, y2) }, ms)) throw AgentError("The swipe was not delivered.")
    }

    /** direction = where to go in the content ("down" shows what is further down). */
    fun scroll(direction: String, element: Int?) {
        val n = element?.let { node(it) }
        if (n != null && n.isScrollable) {
            val action = when (direction) {
                "down" -> AccessibilityAction.ACTION_SCROLL_DOWN
                "up" -> AccessibilityAction.ACTION_SCROLL_UP
                "left" -> AccessibilityAction.ACTION_SCROLL_LEFT
                else -> AccessibilityAction.ACTION_SCROLL_RIGHT
            }
            val generic = if (direction == "down" || direction == "right") AccessibilityNodeInfo.ACTION_SCROLL_FORWARD else AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD
            if (n.performAction(action.id) || n.performAction(generic)) return
        }
        val area = n?.let { Rect().also { r -> it.getBoundsInScreen(r) } } ?: screenSize().let { Rect(0, 0, it.x, it.y) }
        val cx = area.exactCenterX(); val cy = area.exactCenterY()
        val dy = area.height() * 0.3f; val dx = area.width() * 0.3f
        when (direction) {
            "down" -> swipe(cx, cy + dy, cx, cy - dy, 350)
            "up" -> swipe(cx, cy - dy, cx, cy + dy, 350)
            "right" -> swipe(cx + dx, cy, cx - dx, cy, 350)
            "left" -> swipe(cx - dx, cy, cx + dx, cy, 350)
            else -> throw AgentError("direction must be up, down, left or right.")
        }
    }

    fun type(text: String, element: Int?, submit: Boolean) {
        var n = element?.let { node(it) }
        if (n != null && !n.isFocused) {
            n.performAction(AccessibilityNodeInfo.ACTION_CLICK)
            n.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
            Thread.sleep(200)
            n.refresh()
        }
        if (n == null) n = findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
        if (n == null || !n.isEditable) throw AgentError("No text field is focused; tap a field first or pass its element.")
        // Hard rule: the agent never fills in passwords, PINs or other secret fields.
        if (n.isPassword) throw AgentError("That is a password field. Ask the user to type it themselves.")
        val args = Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text) }
        if (!n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)) throw AgentError("This field refused the text.")
        if (submit) {
            n.refresh()
            if (!n.performAction(AccessibilityAction.ACTION_IME_ENTER.id)) throw AgentError("Typed, but this field has no Enter action; tap the send/search button.")
        }
    }

    fun key(k: String) {
        val action = when (k) {
            "back" -> GLOBAL_ACTION_BACK
            "home" -> GLOBAL_ACTION_HOME
            "recents" -> GLOBAL_ACTION_RECENTS
            "notifications" -> GLOBAL_ACTION_NOTIFICATIONS
            "quick_settings" -> GLOBAL_ACTION_QUICK_SETTINGS
            "enter" -> {
                val f = findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: throw AgentError("No focused text field.")
                if (!f.performAction(AccessibilityAction.ACTION_IME_ENTER.id)) throw AgentError("Enter is not supported here.")
                return
            }
            else -> throw AgentError("Unknown key '$k'.")
        }
        if (!performGlobalAction(action)) throw AgentError("Key '$k' was refused.")
    }

    /** Opens an app by label or package. Returns the package that was opened. */
    fun launch(app: String): String {
        val pm = packageManager
        val pkg = app.takeIf { pm.getLaunchIntentForPackage(it) != null } ?: run {
            val apps = launchableApps()
            (apps.firstOrNull { it.first.equals(app, true) }
                ?: apps.firstOrNull { it.first.contains(app, true) }
                ?: apps.firstOrNull { it.second.contains(app, true) })?.second
                ?: throw AgentError("No installed app matches '$app'.")
        }
        startActivity(pm.getLaunchIntentForPackage(pkg)!!.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED))
        return pkg
    }

    /** (label, package) of every app with a launcher icon. */
    fun launchableApps(): List<Pair<String, String>> {
        val pm = packageManager
        @Suppress("DEPRECATION")
        return pm.queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)
            .map { it.loadLabel(pm).toString() to it.activityInfo.packageName }
            .distinctBy { it.second }
            .sortedBy { it.first.lowercase() }
    }

    fun openUrl(url: String) {
        val uri = Uri.parse(url)
        if (uri.scheme.isNullOrBlank()) throw AgentError("Give a full URL with its scheme, e.g. https://")
        startActivity(Intent(Intent.ACTION_VIEW, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    /** Brings DroidDeck's agent screen forward (to ask the user something). */
    fun showAgentScreen() {
        startActivity(Intent(this, AgentActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_REORDER_TO_FRONT))
    }
}

/** "Stop" on the agent's progress notification. */
class AgentStopReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = AgentRunner.stop()
}

/** "Turn off" on the agent notification. */
class AgentOffReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = AgentService.turnOff(context)
}
