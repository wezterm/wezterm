package wezterm.companion.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import wezterm.companion.CompanionApp
import wezterm.companion.core.ConnectionState
import wezterm.companion.core.PaneStatus
import wezterm.companion.core.PaneSummary
import wezterm.companion.data.Profile
import wezterm.companion.service.HostSession
import wezterm.companion.service.MonitorService
import wezterm.companion.ui.theme.LocalStatusColors
import wezterm.companion.ui.theme.TerminalFont
import wezterm.companion.ui.theme.forTerminalDisplay

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(
    onOpenPane: (String, ULong) -> Unit,
    onEditProfile: (String) -> Unit,
    onAddProfile: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val app = LocalContext.current.applicationContext as CompanionApp
    val profiles by app.profiles.profiles.collectAsStateWithLifecycle()
    val sessions by app.sessions.sessions.collectAsStateWithLifecycle()
    val settings by app.settings.values.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val localNetwork = rememberLocalNetworkAccess()
    // Ask once, as soon as there is a computer to connect to
    LaunchedEffect(profiles.isNotEmpty()) {
        if (profiles.isNotEmpty() && !localNetwork.isGranted && !LocalNetworkAccess.askedBefore(context)) {
            localNetwork.request()
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("WezTerm Companion") },
                actions = {
                    IconButton(onClick = onAddProfile) {
                        Icon(Icons.Outlined.Add, contentDescription = "Add computer")
                    }
                    IconButton(onClick = onOpenSettings) {
                        Icon(Icons.Outlined.Settings, contentDescription = "Settings")
                    }
                },
            )
        },
    ) { padding ->
        if (profiles.isEmpty()) {
            EmptyState(Modifier.padding(padding), onAddProfile)
            return@Scaffold
        }
        LazyColumn(
            modifier = Modifier.fillMaxSize().padding(padding),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (!localNetwork.isGranted) {
                item {
                    Banner(
                        text = "Allow access to your local network to reach computers on your Wi-Fi.",
                        action = "Allow",
                        onAction = localNetwork::request,
                    )
                }
            }
            if (!settings.monitoring) {
                item {
                    Banner(
                        text = "Monitoring is paused. You won't be notified about prompts.",
                        action = "Resume",
                        onAction = {
                            app.settings.update { it.copy(monitoring = true) }
                            MonitorService.startIfNeeded(context)
                        },
                    )
                }
            }
            for (profile in profiles) {
                val session = sessions[profile.id]
                item(key = "host-${profile.id}") {
                    HostHeader(
                        profile = profile,
                        session = session,
                        onEdit = { onEditProfile(profile.id) },
                        onToggleEnabled = {
                            scope.launch {
                                app.profiles.upsert(profile.copy(enabled = !profile.enabled))
                                MonitorService.startIfNeeded(context)
                            }
                        },
                    )
                }
                if (session != null) {
                    item(key = "panes-${profile.id}") {
                        HostPanes(session, onOpenPane = { onOpenPane(profile.id, it) })
                    }
                }
            }
        }
    }
}

@Composable
private fun EmptyState(modifier: Modifier, onAdd: () -> Unit) {
    Column(
        modifier = modifier.fillMaxSize().padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Icon(
            Icons.Outlined.Computer,
            contentDescription = null,
            modifier = Modifier.size(56.dp),
            tint = MaterialTheme.colorScheme.primary,
        )
        Spacer(Modifier.height(16.dp))
        Text("Connect a computer", style = MaterialTheme.typography.headlineSmall)
        Spacer(Modifier.height(8.dp))
        Text(
            "Get notified on your phone when a terminal program running in WezTerm " +
                "needs a decision, and answer it with a tap.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(24.dp))
        Button(onClick = onAdd) { Text("Add a computer") }
    }
}

@Composable
private fun Banner(text: String, action: String, onAction: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.secondaryContainer,
        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
            TextButton(onClick = onAction) { Text(action) }
        }
    }
}

@Composable
private fun HostHeader(
    profile: Profile,
    session: HostSession?,
    onEdit: () -> Unit,
    onToggleEnabled: () -> Unit,
) {
    val status by (session?.status ?: StoppedStatusFlow).collectAsStateWithLifecycle()
    var menu by remember { mutableStateOf(false) }

    Column(Modifier.fillMaxWidth().padding(top = 16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(
                    profile.displayName,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (profile.name.isNotBlank()) {
                    Text(
                        "${profile.username}@${profile.host}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            when {
                !profile.isComplete -> Text(
                    "Setup incomplete",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.error,
                )
                !profile.enabled -> Text(
                    "Paused",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                else -> ConnectionChip(status)
            }
            Box {
                IconButton(onClick = { menu = true }) {
                    Icon(Icons.Outlined.MoreVert, contentDescription = "More for ${profile.displayName}")
                }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Edit") }, onClick = { menu = false; onEdit() })
                    if (session != null) {
                        DropdownMenuItem(
                            text = { Text("Reconnect now") },
                            onClick = { menu = false; session.reconnectNow() },
                        )
                    }
                    DropdownMenuItem(
                        text = { Text(if (profile.enabled) "Pause" else "Resume") },
                        onClick = { menu = false; onToggleEnabled() },
                    )
                }
            }
        }
        val detail = status.detail
        if (profile.enabled && status.state == ConnectionState.DISCONNECTED && detail != null) {
            Spacer(Modifier.height(4.dp))
            Text(
                detail,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                maxLines = 4,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun HostPanes(session: HostSession, onOpenPane: (ULong) -> Unit) {
    val panes by session.panes.collectAsStateWithLifecycle()
    val status by session.status.collectAsStateWithLifecycle()
    val now by produceState(System.currentTimeMillis()) {
        while (true) {
            delay(15_000)
            value = System.currentTimeMillis()
        }
    }
    if (status.state == ConnectionState.CONNECTED && panes.isEmpty()) {
        Text(
            "No panes are open in WezTerm.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(vertical = 8.dp),
        )
        return
    }
    // Mirror WezTerm: tabs in tab-bar order, numbered per window, and
    // panes in each tab from left to right and top to bottom
    val tabs = panes.groupBy { it.tabId }.values.sortedBy { it.first().tabIndex }
    val windows = tabs.map { it.first().windowId }.distinct()
    Column(modifier = Modifier.padding(top = 4.dp)) {
        for (tab in tabs) {
            val first = tab.first()
            val number = tabs.filter { it.first().windowId == first.windowId }.indexOf(tab) + 1
            TabHeader(
                window = if (windows.size > 1) windows.indexOf(first.windowId) + 1 else null,
                number = number,
                tab = tab,
            )
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (pane in tab.sortedBy { it.paneIndex }) {
                    PaneRow(pane, now, onClick = { onOpenPane(pane.paneId) })
                }
            }
        }
    }
}

/**
 * Names a tab the way WezTerm's tab bar does: its own title if it has one,
 * otherwise the title of its active pane. A tab with a single pane shows
 * only its number, as its card already carries the title.
 */
@Composable
private fun TabHeader(window: Int?, number: Int, tab: List<PaneSummary>) {
    val title = tab.first().tabTitle.ifBlank {
        if (tab.size > 1) (tab.firstOrNull { it.isActive } ?: tab.first()).title else ""
    }
    val label = listOfNotNull(
        window?.let { "Window $it" },
        "Tab $number",
        title.takeIf { it.isNotBlank() },
    ).joinToString(" · ")
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().padding(start = 4.dp, top = 12.dp, bottom = 6.dp)
            .semantics(mergeDescendants = true) { heading() },
    ) {
        Text(
            label,
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (tab.size > 1) {
            Text(
                "${tab.size} panes",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 8.dp),
            )
        }
    }
}

@Composable
private fun PaneRow(pane: PaneSummary, now: Long, onClick: () -> Unit) {
    val attention = pane.attention
    val statusColors = LocalStatusColors.current
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().clickable(onClick = onClick),
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                StatusDot(pane.status)
                Spacer(Modifier.width(10.dp))
                Text(
                    pane.title.ifBlank { "Pane ${pane.paneId}" },
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    ago(pane.lastOutputMs.toLong(), now),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            val location = listOfNotNull(
                pane.position.takeIf { it.isNotBlank() },
                pane.workingDir?.let(::shortPath),
            ).joinToString(" · ")
            if (location.isNotEmpty()) {
                Text(
                    location,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(start = 20.dp, top = 2.dp),
                )
            }
            if (attention != null) {
                Spacer(Modifier.height(8.dp))
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = statusColors.attention.copy(alpha = 0.14f),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(horizontal = 10.dp, vertical = 8.dp)) {
                        Text(
                            attention.kind.headline(),
                            style = MaterialTheme.typography.labelMedium,
                            color = statusColors.attention,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Text(
                            attention.prompt,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            } else if (pane.lastLine.isNotBlank()) {
                Text(
                    pane.lastLine.forTerminalDisplay(),
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = TerminalFont,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(start = 20.dp, top = 4.dp),
                )
            }
        }
    }
}

/** `file://host/Users/me/dev/project` -> `~/dev/project` style shortening */
private fun shortPath(url: String): String {
    val path = url.removePrefix("file://").let { p -> p.indexOf('/').let { if (it >= 0) p.substring(it) else p } }
    val parts = path.trimEnd('/').split('/').filter { it.isNotEmpty() }
    return when {
        parts.size >= 2 && (parts[0] == "home" || parts[0] == "Users") ->
            (listOf("~") + parts.drop(2)).joinToString("/")
        else -> path
    }
}
