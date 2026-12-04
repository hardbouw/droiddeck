package za.co.hbit.droiddeck.agent

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import za.co.hbit.droiddeck.R

/** DroidDeck's agent screen: a chat with the agent, its on/off switch in the top bar. */
class AgentActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { MaterialTheme { Surface(Modifier.fillMaxSize()) { AgentScreen(onAnswered = { moveTaskToBack(true) }) } } }
    }
}

/** A row of the conversation: one message, or a run of steps shown folded. */
private sealed interface Row {
    data class Message(val entry: AgentRunner.Entry, val isAnswer: Boolean) : Row
    data class Steps(val steps: List<String>) : Row
}

private fun rows(log: List<AgentRunner.Entry>, done: Boolean): List<Row> {
    val out = mutableListOf<Row>()
    val steps = mutableListOf<String>()
    fun flush() { if (steps.isNotEmpty()) { out += Row.Steps(steps.toList()); steps.clear() } }
    val lastAgent = log.indexOfLast { it.kind == "agent" }
    log.forEachIndexed { i, e ->
        if (e.kind == "step") steps += e.text
        else { flush(); out += Row.Message(e, done && i == lastAgent) }
    }
    flush()
    return out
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
    // The draft survives recreation (rememberSaveable) and the process being killed (DraftStore);
    // it is cleared only once the agent has accepted it.
    var task by rememberSaveable(stateSaver = TextFieldValue.Saver) {
        val draft = DraftStore.load(ctx)
        mutableStateOf(TextFieldValue(draft, TextRange(draft.length)))
    }
    fun setTask(text: String) {
        task = TextFieldValue(text, TextRange(text.length))
        DraftStore.save(ctx, text)
    }
    var reply by remember { mutableStateOf("") }
    var message by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { ToolifyLink.load(ctx) }
    val toolifyUser by ToolifyLink.linkedAs
    val toolifyProgress by ToolifyLink.progress
    val status by AgentRunner.status
    val question by AgentRunner.question
    val busy = status == AgentRunner.Status.RUNNING || status == AgentRunner.Status.ASKING
    remember { AgentRunner.restore(ctx); true }
    val log = AgentRunner.log
    val rows = rows(log, status == AgentRunner.Status.DONE)
    val listState = rememberLazyListState()
    LaunchedEffect(log.size) { if (rows.isNotEmpty()) listState.animateScrollToItem(rows.size - 1) }

    fun run(text: String) {
        message = AgentRunner.start(ctx, text.trim())
        if (message == null) {
            setTask("")
            // Get out of the way so the agent starts from the app that was open before.
            onAnswered()
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text(stringResource(R.string.agent_title))
                        Text(
                            stringResource(if (enabled) R.string.agent_control_on else R.string.agent_control_off),
                            style = MaterialTheme.typography.bodySmall,
                            color = if (enabled) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        toolifyUser?.let { Text(stringResource(R.string.agent_toolify_linked, it), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                    }
                },
                actions = {
                    Switch(checked = enabled, onCheckedChange = { on ->
                        if (on) AgentService.turnOn(ctx) else AgentService.turnOff(ctx)
                        tick++
                    })
                    Box {
                        IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, contentDescription = null) }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.agent_clear)) },
                                enabled = !busy && log.isNotEmpty(),
                                onClick = { AgentRunner.clear(ctx); menu = false },
                            )
                            if (toolifyUser == null) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.agent_link_toolify)) },
                                    enabled = !busy,
                                    onClick = { menu = false; ctx.startActivity(android.content.Intent(ctx, za.co.hbit.droiddeck.ScanActivity::class.java)) },
                                )
                            } else {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.agent_unlink_toolify, toolifyUser ?: "")) },
                                    enabled = !busy,
                                    onClick = { menu = false; ToolifyLink.unlink(ctx) },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.agent_remove_key)) },
                                enabled = hasKey && !busy,
                                onClick = { ApiKeyStore.clear(ctx); hasKey = false; menu = false },
                            )
                        }
                    }
                },
            )
        },
        bottomBar = {
            Surface(tonalElevation = 3.dp) {
                Column(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    question?.let { q -> QuestionCard(q, reply, { reply = it }) { a -> AgentRunner.reply(a); reply = ""; onAnswered() } }
                    if (busy && question == null) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Column(Modifier.weight(1f)) {
                                Text(stringResource(R.string.agent_working), style = MaterialTheme.typography.titleSmall)
                                Text(
                                    log.lastOrNull { it.kind == "step" || it.kind == "agent" }?.text ?: "",
                                    style = MaterialTheme.typography.bodySmall, maxLines = 1,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                Spacer(Modifier.height(6.dp))
                                LinearProgressIndicator(Modifier.fillMaxWidth())
                            }
                            FilledTonalButton(onClick = { AgentRunner.stop() }) {
                                Icon(Icons.Filled.Close, contentDescription = null, Modifier.size(18.dp))
                                Spacer(Modifier.width(4.dp))
                                Text(stringResource(R.string.agent_stop))
                            }
                        }
                    } else if (!busy) {
                        message?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
                        if (!enabled || !connected) {
                            Text(
                                stringResource(if (enabled) R.string.agent_connecting else R.string.agent_off_hint),
                                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            OutlinedTextField(
                                value = task, onValueChange = { if (it.text != task.text) DraftStore.save(ctx, it.text); task = it }, modifier = Modifier.weight(1f),
                                placeholder = { Text(stringResource(R.string.agent_task_label)) },
                                shape = RoundedCornerShape(24.dp), maxLines = 4, enabled = hasKey,
                            )
                            Spacer(Modifier.width(8.dp))
                            FilledIconButton(
                                onClick = { run(task.text) },
                                enabled = task.text.isNotBlank() && hasKey && connected,
                                modifier = Modifier.size(52.dp),
                            ) { Icon(Icons.AutoMirrored.Filled.Send, contentDescription = stringResource(R.string.agent_run)) }
                        }
                    }
                }
            }
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            toolifyProgress?.let { p ->
                Card(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer)) {
                    Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(p, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
                        IconButton(onClick = { ToolifyLink.progress.value = null }) { Icon(Icons.Filled.Close, contentDescription = null) }
                    }
                }
            }
            if (!hasKey) {
                KeyCard(keyInput, { keyInput = it }) { ApiKeyStore.save(ctx, keyInput); keyInput = ""; hasKey = true }
            }
            if (rows.isEmpty()) {
                EmptyState(enabled = hasKey && connected) { example -> setTask(example) }
            } else {
                SelectionContainer(Modifier.weight(1f)) {
                    LazyColumn(
                        state = listState,
                        contentPadding = PaddingValues(16.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.fillMaxSize(),
                    ) {
                        itemsIndexed(rows) { _, row ->
                            when (row) {
                                is Row.Steps -> StepsRow(row.steps, startOpen = busy && row === rows.last())
                                is Row.Message -> MessageBubble(row.entry, row.isAnswer)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MessageBubble(e: AgentRunner.Entry, isAnswer: Boolean) {
    val cs = MaterialTheme.colorScheme
    val mine = e.kind == "you"
    val (bg, fg) = when {
        mine -> cs.primary to cs.onPrimary
        e.kind == "error" -> cs.errorContainer to cs.onErrorContainer
        isAnswer -> cs.primaryContainer to cs.onPrimaryContainer
        else -> cs.surfaceVariant to cs.onSurfaceVariant
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = if (mine) Arrangement.End else Arrangement.Start) {
        Surface(
            color = bg, contentColor = fg,
            shape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomStart = if (mine) 18.dp else 4.dp, bottomEnd = if (mine) 4.dp else 18.dp),
            modifier = Modifier.widthIn(max = 320.dp),
        ) {
            Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
                if (isAnswer || e.kind == "error") {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(if (isAnswer) Icons.Filled.CheckCircle else Icons.Filled.Warning, contentDescription = null, Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(
                            stringResource(if (isAnswer) R.string.agent_answer_title else R.string.agent_failed),
                            style = MaterialTheme.typography.labelLarge,
                        )
                    }
                    Spacer(Modifier.height(4.dp))
                }
                Text(e.text, style = if (isAnswer) MaterialTheme.typography.bodyLarge else MaterialTheme.typography.bodyMedium)
            }
        }
    }
}

@Composable
private fun StepsRow(steps: List<String>, startOpen: Boolean) {
    var open by remember { mutableStateOf(false) }
    val show = open || startOpen
    Column(Modifier.fillMaxWidth().padding(start = 8.dp)) {
        Row(
            Modifier.clickable { open = !show }.padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(R.string.agent_steps, steps.size),
                style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Icon(
                if (show) Icons.Filled.KeyboardArrowUp else Icons.Filled.KeyboardArrowDown,
                contentDescription = null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (show) {
            Column(Modifier.padding(start = 8.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                steps.forEach {
                    Text("• $it", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

@Composable
private fun QuestionCard(q: String, reply: String, onReply: (String) -> Unit, send: (String) -> Unit) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer)) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(stringResource(R.string.agent_needs_you), style = MaterialTheme.typography.labelLarge)
            Text(q, style = MaterialTheme.typography.bodyLarge)
            OutlinedTextField(
                value = reply, onValueChange = onReply, modifier = Modifier.fillMaxWidth(),
                placeholder = { Text(stringResource(R.string.agent_answer)) }, maxLines = 3,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (reply.isBlank()) {
                    Button(onClick = { send("Yes") }) { Text(stringResource(R.string.agent_yes)) }
                    OutlinedButton(onClick = { send("No") }) { Text(stringResource(R.string.agent_no)) }
                } else {
                    Button(onClick = { send(reply) }) { Text(stringResource(R.string.agent_send)) }
                }
            }
        }
    }
}

@Composable
private fun KeyCard(keyInput: String, onChange: (String) -> Unit, save: () -> Unit) {
    Card(Modifier.fillMaxWidth().padding(16.dp)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Lock, contentDescription = null, Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(stringResource(R.string.agent_key_label), style = MaterialTheme.typography.titleSmall)
            }
            Text(stringResource(R.string.agent_key_intro), style = MaterialTheme.typography.bodySmall)
            OutlinedTextField(
                value = keyInput, onValueChange = onChange, singleLine = true, modifier = Modifier.fillMaxWidth(),
                visualTransformation = PasswordVisualTransformation(),
                placeholder = { Text("sk-ant-…") },
            )
            Button(enabled = keyInput.isNotBlank(), onClick = save, modifier = Modifier.align(Alignment.End)) {
                Text(stringResource(R.string.agent_save))
            }
        }
    }
}

@Composable
private fun ColumnScope.EmptyState(enabled: Boolean, pick: (String) -> Unit) {
    Column(
        Modifier.weight(1f).fillMaxWidth().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(stringResource(R.string.agent_empty_title), style = MaterialTheme.typography.titleLarge)
        Text(
            stringResource(R.string.agent_empty_hint), style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        )
        Spacer(Modifier.height(4.dp))
        listOf(R.string.agent_example_1, R.string.agent_example_2, R.string.agent_example_3).forEach { id ->
            val text = stringResource(id)
            SuggestionChip(onClick = { pick(text) }, label = { Text(text) }, enabled = true)
        }
        Spacer(Modifier.height(8.dp))
        Text(
            stringResource(R.string.agent_privacy), style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (enabled) 1f else 0.8f),
            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        )
    }
}

