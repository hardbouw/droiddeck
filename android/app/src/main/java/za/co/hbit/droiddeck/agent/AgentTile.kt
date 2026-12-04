package za.co.hbit.droiddeck.agent

import android.app.PendingIntent
import android.content.Intent
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import za.co.hbit.droiddeck.R

/**
 * Quick Settings "Agent control": one tap on, one tap off (turn it off before banking).
 * Turning on is one tap only after the one-time adb grant of WRITE_SECURE_SETTINGS; without
 * it the tile opens DroidDeck's switch in Android's accessibility settings instead.
 */
class AgentTile : TileService() {
    override fun onStartListening() {
        val on = AgentService.isEnabled(this)
        qsTile?.apply {
            state = if (on) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            label = getString(R.string.agent_control)
            subtitle = getString(if (on) R.string.agent_tile_on else R.string.agent_tile_off)
            updateTile()
        }
    }

    override fun onClick() {
        if (AgentService.isEnabled(this)) {
            AgentService.turnOff(this)
        } else if (AgentService.canSwitchDirectly(this)) {
            AgentService.turnOn(this)
        } else {
            val details = Intent("android.settings.ACCESSIBILITY_DETAILS_SETTINGS")
                .putExtra(Intent.EXTRA_COMPONENT_NAME, AgentService.component(this).flattenToString())
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            if (android.os.Build.VERSION.SDK_INT >= 34) {
                startActivityAndCollapse(PendingIntent.getActivity(this, 7, details, PendingIntent.FLAG_IMMUTABLE))
            } else {
                @Suppress("DEPRECATION", "StartActivityAndCollapseDeprecated")
                startActivityAndCollapse(details)
            }
            return
        }
        // The setting changes at once; the service binds a moment later.
        qsTile?.let { onStartListening() }
    }
}
