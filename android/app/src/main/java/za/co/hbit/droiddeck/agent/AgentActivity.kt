package za.co.hbit.droiddeck.agent

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import za.co.hbit.droiddeck.R

/** DroidDeck's agent screen: switch agent control, keep the API key, give a task, watch it work. */
class AgentActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { MaterialTheme { Surface(Modifier.fillMaxSize()) { AgentScreen(onAnswered = { moveTaskToBack(true) }) } } }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AgentScreen(onAnswered: () -> Unit) {
    val ctx = LocalContext.current
    var tick by remember { mutableIntStateOf(0) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) tick++ }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    // The service connects a moment after the setting changes; re-check while this screen is open.
    LaunchedEffect(Unit) { while (true) { kotlinx.coroutines.delay(1000); tick++ } }
    val enabled = remember(tick) { AgentService.isEnabled(ctx) }
    val connected = remember(tick) { AgentService.instance != null }
    var hasKey by remember { mutableStateOf(ApiKeyStore.has(ctx)) }
    var keyInput by remember { mutableStateOf("") }
    var task by remember { mutableStateOf("") }
    var reply by remember { mutableStateOf("") }
    var message by remember { mutableStateOf<String?>(null) }
    val status by AgentRunner.status
    val question by AgentRunner.question
    val listState = rememberLazyListState()
    LaunchedEffect(AgentRunner.log.size) { if (AgentRunner.log.isNotEmpty()) listState.animateScrollToItem(AgentRunner.log.size - 1) }

    Scaffold(topBar = { TopAppBar(title = { Text(stringResource(R.string.agent_title)) }) }) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Card(Modifier.fillMaxWidth()) {
                Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(stringResource(R.string.agent_control), style = MaterialTheme.typography.titleSmall)
                        Text(
                            stringResource(if (enabled) R.string.agent_control_on else R.string.agent_control_off),
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                    Switch(checked = enabled, onCheckedChange = { on ->
                        if (on) AgentService.turnOn(ctx) else AgentService.turnOff(ctx)
                        tick++
                    })
                }
            }

            if (!hasKey) {
                Text(stringResource(R.string.agent_key_intro), style = MaterialTheme.typography.bodySmall)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = keyInput, onValueChange = { keyInput = it }, singleLine = true,
                        label = { Text(stringResource(R.string.agent_key_label)) },
                        visualTransformation = PasswordVisualTransformation(),
                        modifier = Modifier.weight(1f),
                    )
                    Spacer(Modifier.width(8.dp))
                    Button(enabled = keyInput.isNotBlank(), onClick = {
                        ApiKeyStore.save(ctx, keyInput); keyInput = ""; hasKey = true
                    }) { Text(stringResource(R.string.agent_save)) }
                }
            } else {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(R.string.agent_key_saved), style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                    TextButton(enabled = !AgentRunner.isBusy, onClick = { ApiKeyStore.clear(ctx); hasKey = false }) { Text(stringResource(R.string.remove)) }
                }
            }

            question?.let { q ->
                Card(Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer)) {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(q, style = MaterialTheme.typography.bodyLarge)
                        OutlinedTextField(value = reply, onValueChange = { reply = it }, modifier = Modifier.fillMaxWidth(),
                            label = { Text(stringResource(R.string.agent_answer)) })
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(onClick = { AgentRunner.reply(reply.ifBlank { "Yes" }); reply = ""; onAnswered() }) {
                                Text(if (reply.isBlank()) stringResource(R.string.agent_yes) else stringResource(R.string.agent_send))
                            }
                            OutlinedButton(onClick = { AgentRunner.reply("No"); reply = ""; onAnswered() }) { Text(stringResource(R.string.agent_no)) }
                        }
                    }
                }
            }

            OutlinedTextField(
                value = task, onValueChange = { task = it }, modifier = Modifier.fillMaxWidth(), minLines = 2,
                label = { Text(stringResource(R.string.agent_task_label)) }, enabled = !AgentRunner.isBusy,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                if (AgentRunner.isBusy) {
                    Button(onClick = { AgentRunner.stop() }, colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.error)) {
                        Text(stringResource(R.string.agent_stop))
                    }
                    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                } else {
                    Button(enabled = task.isNotBlank() && hasKey && connected, onClick = {
                        message = AgentRunner.start(ctx, task.trim())
                        // Get out of the way so the agent starts from the app that was open before.
                        if (message == null && question == null) onAnswered()
                    }) { Text(stringResource(R.string.agent_run)) }
                    if (enabled && !connected) Text(stringResource(R.string.agent_connecting), style = MaterialTheme.typography.bodySmall)
                }
            }
            message?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            Text(stringResource(R.string.agent_privacy), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (status == AgentRunner.Status.DONE) Text(stringResource(R.string.agent_done), color = MaterialTheme.colorScheme.primary)

            SelectionContainer(Modifier.weight(1f)) {
                LazyColumn(state = listState, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    items(AgentRunner.log) { e ->
                        val color = when (e.kind) {
                            "you" -> MaterialTheme.colorScheme.primary
                            "error" -> MaterialTheme.colorScheme.error
                            "step" -> MaterialTheme.colorScheme.onSurfaceVariant
                            else -> MaterialTheme.colorScheme.onSurface
                        }
                        Text(
                            (if (e.kind == "step") "· " else if (e.kind == "you") "› " else "") + e.text,
                            color = color,
                            style = if (e.kind == "step") MaterialTheme.typography.bodySmall else MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
        }
    }
}
