package wezterm.companion.ui

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.Send
import androidx.compose.material.icons.automirrored.outlined.WrapText
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.KeyboardArrowUp
import androidx.compose.material.icons.automirrored.outlined.KeyboardReturn
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.draw.scale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import wezterm.companion.CompanionApp
import wezterm.companion.core.ConnectionState
import wezterm.companion.core.InputAction
import wezterm.companion.core.Key
import wezterm.companion.core.PaneScreen as PaneScreenData
import wezterm.companion.service.HostSession
import wezterm.companion.service.locationOf
import wezterm.companion.ui.theme.LocalTerminalColors
import wezterm.companion.ui.theme.TerminalFont
import wezterm.companion.ui.theme.forTerminalDisplay
import wezterm.companion.voice.SpeechInput
import wezterm.companion.voice.rememberSpeechInput


/** A key on the quick-keys row, drawn as [icon] if it has one, else as [label] */
private data class QuickKey(
    val label: String,
    val description: String,
    val actions: List<InputAction>,
    val icon: ImageVector? = null,
)

private val quickKeys = listOf(
    QuickKey("Enter", "Enter", listOf(InputAction.Key(Key.ENTER)), Icons.AutoMirrored.Outlined.KeyboardReturn),
    QuickKey("Esc", "Escape", listOf(InputAction.Key(Key.ESCAPE))),
    QuickKey("Up", "Up", listOf(InputAction.Key(Key.UP)), Icons.Outlined.KeyboardArrowUp),
    QuickKey("Down", "Down", listOf(InputAction.Key(Key.DOWN)), Icons.Outlined.KeyboardArrowDown),
    QuickKey("Tab", "Tab", listOf(InputAction.Key(Key.TAB))),
    QuickKey("⇧Tab", "Shift Tab", listOf(InputAction.Key(Key.SHIFT_TAB))),
    QuickKey("y", "y", listOf(InputAction.Text("y"))),
    QuickKey("n", "n", listOf(InputAction.Text("n"))),
    QuickKey("1", "1", listOf(InputAction.Text("1"))),
    QuickKey("2", "2", listOf(InputAction.Text("2"))),
    QuickKey("3", "3", listOf(InputAction.Text("3"))),
    QuickKey("^C", "Control C", listOf(InputAction.Key(Key.CTRL_C))),
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PaneScreen(profileId: String, paneId: ULong, onBack: () -> Unit) {
    val app = LocalContext.current.applicationContext as CompanionApp
    val sessions by app.sessions.sessions.collectAsStateWithLifecycle()
    val session = sessions[profileId]
    val profile = app.profiles.get(profileId)
    val profileCount = app.profiles.profiles.collectAsStateWithLifecycle().value.size
    val status by (session?.status ?: StoppedStatusFlow).collectAsStateWithLifecycle()
    val screen by (session?.screen ?: NoScreenFlow).collectAsStateWithLifecycle()
    val panes by (session?.panes ?: NoPanesFlow).collectAsStateWithLifecycle()
    val settings by app.settings.values.collectAsStateWithLifecycle()
    val summary = panes.find { it.paneId == paneId }
    val attention = summary?.attention ?: screen?.attention?.takeIf { screen?.paneId == paneId }

    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    var sending by remember { mutableStateOf(false) }

    DisposableEffect(session, paneId) {
        session?.watch(paneId)
        onDispose { session?.watch(null) }
    }

    fun send(block: suspend (HostSession) -> Unit) {
        val s = session ?: return
        scope.launch {
            sending = true
            try {
                block(s)
            } catch (e: Exception) {
                snackbar.showSnackbar(HostSession.describe(e))
            } finally {
                sending = false
            }
        }
    }

    val connected = status.state == ConnectionState.CONNECTED

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text(
                            summary?.title?.ifBlank { null } ?: screen?.title ?: "Pane $paneId",
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            style = MaterialTheme.typography.titleMedium,
                        )
                        Text(
                            // Where the pane is, as notifications say it
                            listOfNotNull(
                                profile?.displayName?.takeIf { profileCount > 1 },
                                panes.locationOf(paneId),
                            ).joinToString(" · ").ifEmpty { profile?.displayName.orEmpty() },
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Outlined.ArrowBack, contentDescription = "Back")
                    }
                },
                actions = {
                    IconToggleButton(
                        checked = settings.wrapLines,
                        onCheckedChange = { wrap -> app.settings.update { it.copy(wrapLines = wrap) } },
                    ) {
                        Icon(Icons.AutoMirrored.Outlined.WrapText, contentDescription = "Wrap lines")
                    }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(top = padding.calculateTopPadding())
                .navigationBarsPadding()
                .imePadding()
        ) {
            Box(Modifier.weight(1f).fillMaxWidth()) {
                val current = screen?.takeIf { it.paneId == paneId }
                when {
                    current != null -> TerminalView(current, wrap = settings.wrapLines)
                    !connected -> CenterMessage(status.detail ?: "Not connected")
                    summary == null && panes.isNotEmpty() -> CenterMessage("This pane was closed")
                    else -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator()
                    }
                }
            }

            AnimatedVisibility(visible = attention != null) {
                attention?.let { a ->
                    Box(
                        Modifier
                            .heightIn(max = 360.dp)
                            .verticalScroll(rememberScrollState())
                            .padding(horizontal = 12.dp, vertical = 8.dp)
                    ) {
                        AttentionCard(
                            attention = a,
                            enabled = connected && !sending,
                            showContext = false,
                            onOption = { index ->
                                send { it.chooseOption(paneId, a.signature, index) }
                            },
                        )
                    }
                }
            }

            QuickKeysRow(enabled = connected) { key -> send { it.send(paneId, key.actions) } }

            ReplyBar(
                enabled = connected,
                sending = sending,
                onSend = { text -> send { it.sendText(paneId, text) } },
            )
        }
    }
}

@Composable
private fun CenterMessage(text: String) {
    Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
        Text(
            text,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/**
 * Renders the pane's text. The font is sized so that the terminal's full
 * width fits the screen when possible; below a readable minimum the text
 * scrolls sideways (or wraps, if the user prefers).
 */
@Composable
private fun TerminalView(screen: PaneScreenData, wrap: Boolean) {
    val colors = LocalTerminalColors.current
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val listState = rememberLazyListState()

    // Follow the output while the user is at the bottom
    val atBottom by remember {
        derivedStateOf {
            val info = listState.layoutInfo
            val last = info.visibleItemsInfo.lastOrNull()
            last == null || last.index >= info.totalItemsCount - 1
        }
    }
    var follow by remember { mutableStateOf(true) }
    LaunchedEffect(listState.isScrollInProgress) {
        if (listState.isScrollInProgress) follow = atBottom
    }
    LaunchedEffect(screen.lines.size, screen.lines.lastOrNull(), follow) {
        if (follow && screen.lines.isNotEmpty()) {
            listState.scrollToItem(screen.lines.size - 1)
        }
    }
    LaunchedEffect(atBottom) { if (atBottom) follow = true }

    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            .padding(horizontal = 8.dp)
            .background(colors.background, RoundedCornerShape(12.dp))
            .border(1.dp, colors.border, RoundedCornerShape(12.dp))
    ) {
        val horizontalPadding = 10.dp
        val available = maxWidth - horizontalPadding * 2
        val charWidthPerSp = remember(measurer) {
            val layout = measurer.measure("M".repeat(10), TextStyle(fontFamily = TerminalFont, fontSize = 10.sp))
            with(density) { layout.size.width.toDp() } / 100f
        }
        val cols = screen.cols.toInt().coerceAtLeast(20)
        val fitSp = (available / (charWidthPerSp * cols)).coerceIn(MIN_FONT_SP, MAX_FONT_SP)
        val fontSize = fitSp.sp
        val contentWidth = charWidthPerSp * fitSp * cols
        val needsHorizontalScroll = !wrap && contentWidth > available
        val style = TextStyle(
            fontFamily = TerminalFont,
            fontSize = fontSize,
            lineHeight = (fitSp * 1.25f).sp,
            color = colors.foreground,
        )

        val horizontal = rememberScrollState()
        Box(
            Modifier
                .fillMaxSize()
                .then(if (needsHorizontalScroll) Modifier.horizontalScroll(horizontal) else Modifier)
        ) {
            LazyColumn(
                state = listState,
                modifier = if (needsHorizontalScroll) {
                    Modifier.width(contentWidth + horizontalPadding * 2).fillMaxSize()
                } else {
                    Modifier.fillMaxSize()
                },
                contentPadding = PaddingValues(horizontal = horizontalPadding, vertical = 8.dp),
            ) {
                itemsIndexed(screen.lines) { index, line ->
                    val isCursorLine = screen.cursorLine?.toInt() == index
                    Text(
                        text = line.ifEmpty { " " }.forTerminalDisplay(),
                        style = style,
                        softWrap = wrap,
                        maxLines = if (wrap) Int.MAX_VALUE else 1,
                        modifier = if (isCursorLine) {
                            Modifier.fillMaxWidth().background(colors.cursor.copy(alpha = 0.10f))
                        } else {
                            Modifier.fillMaxWidth()
                        },
                    )
                }
            }
        }
    }
}

private const val MIN_FONT_SP = 7.5f
private const val MAX_FONT_SP = 13f

@Composable
private fun QuickKeysRow(enabled: Boolean, onKey: (QuickKey) -> Unit) {
    LazyRow(
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        items(quickKeys) { key ->
            Surface(
                onClick = { onKey(key) },
                enabled = enabled,
                shape = RoundedCornerShape(10.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.heightIn(min = 44.dp).widthIn(min = 52.dp),
            ) {
                val tint = if (enabled) MaterialTheme.colorScheme.onSurface
                else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
                Box(Modifier.padding(horizontal = 14.dp), contentAlignment = Alignment.Center) {
                    if (key.icon != null) {
                        Icon(key.icon, contentDescription = key.description, tint = tint, modifier = Modifier.size(20.dp))
                    } else {
                        Text(
                            key.label,
                            style = MaterialTheme.typography.labelLarge,
                            fontFamily = TerminalFont,
                            color = tint,
                            modifier = Modifier.semantics { contentDescription = key.description },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ReplyBar(enabled: Boolean, sending: Boolean, onSend: (String) -> Unit) {
    val context = LocalContext.current
    val speech = rememberSpeechInput()
    var text by rememberSaveable { mutableStateOf("") }

    val fallbackLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        result.data
            ?.getStringArrayListExtra(android.speech.RecognizerIntent.EXTRA_RESULTS)
            ?.firstOrNull()
            ?.let { heard -> text = listOf(text, heard).filter { it.isNotBlank() }.joinToString(" ") }
    }
    val startListening = {
        if (speech.isAvailable) {
            speech.start { heard -> text = listOf(text, heard).filter { it.isNotBlank() }.joinToString(" ") }
        } else {
            fallbackLauncher.launch(SpeechInput.recognizerIntent())
        }
    }
    val permissionLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) startListening()
    }

    val listening = speech.state != SpeechInput.State.Idle
    val submit = {
        val value = text.trim()
        if (value.isNotEmpty()) {
            onSend(value)
            text = ""
        }
    }

    Column(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 8.dp)) {
        speech.error?.let { message ->
            LaunchedEffect(message) {
                kotlinx.coroutines.delay(3000)
                speech.clearError()
            }
            Text(
                message,
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(start = 4.dp, bottom = 4.dp),
            )
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = if (listening && speech.partial.isNotEmpty()) {
                    listOf(text, speech.partial).filter { it.isNotBlank() }.joinToString(" ")
                } else {
                    text
                },
                onValueChange = { if (!listening) text = it },
                modifier = Modifier.weight(1f),
                placeholder = { Text(if (listening) "Listening…" else "Reply to the terminal") },
                enabled = enabled,
                maxLines = 4,
                shape = RoundedCornerShape(24.dp),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { submit() }),
            )
            Spacer(Modifier.width(6.dp))
            val levelScale by animateFloatAsState(1f + speech.level * 0.25f, label = "mic-level")
            FilledIconButton(
                onClick = {
                    when {
                        listening -> speech.stop()
                        ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) ==
                            PackageManager.PERMISSION_GRANTED || !speech.isAvailable -> startListening()
                        else -> permissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                    }
                },
                enabled = enabled,
                modifier = Modifier.size(48.dp).scale(if (listening) levelScale else 1f),
                colors = if (listening) {
                    IconButtonDefaults.filledIconButtonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    )
                } else {
                    IconButtonDefaults.filledTonalIconButtonColors()
                },
                shape = CircleShape,
            ) {
                Icon(
                    if (listening) Icons.Outlined.Stop else Icons.Outlined.Mic,
                    contentDescription = if (listening) "Stop listening" else "Speak a reply",
                )
            }
            Spacer(Modifier.width(4.dp))
            FilledIconButton(
                onClick = submit,
                enabled = enabled && !sending && text.isNotBlank() && !listening,
                modifier = Modifier.size(48.dp),
                shape = CircleShape,
            ) {
                if (sending) {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                } else {
                    Icon(Icons.AutoMirrored.Outlined.Send, contentDescription = "Send")
                }
            }
        }
    }
}
