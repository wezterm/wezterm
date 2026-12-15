package wezterm.companion.ui

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import wezterm.companion.core.Attention
import wezterm.companion.core.AttentionKind
import wezterm.companion.core.ConnectionState
import wezterm.companion.core.ConnectionStatus
import wezterm.companion.core.PaneScreen
import wezterm.companion.core.PaneStatus
import wezterm.companion.core.PaneSummary
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import wezterm.companion.service.HostKeyRequest
import wezterm.companion.ui.theme.LocalStatusColors
import wezterm.companion.ui.theme.LocalTerminalColors
import wezterm.companion.ui.theme.TerminalFont
import wezterm.companion.ui.theme.forTerminalDisplay

@Composable
fun StatusDot(status: PaneStatus, modifier: Modifier = Modifier) {
    val colors = LocalStatusColors.current
    val color = when (status) {
        PaneStatus.BUSY -> colors.busy
        PaneStatus.QUIET -> colors.quiet
        PaneStatus.NEEDS_ATTENTION -> colors.attention
    }
    val alpha = if (status == PaneStatus.BUSY) {
        val transition = rememberInfiniteTransition(label = "busy")
        val a by transition.animateFloat(
            initialValue = 1f,
            targetValue = 0.35f,
            animationSpec = infiniteRepeatable(tween(700), RepeatMode.Reverse),
            label = "busy-alpha",
        )
        a
    } else {
        1f
    }
    Box(
        modifier
            .size(10.dp)
            .alpha(alpha)
            .background(color, CircleShape)
    )
}

@Composable
fun ConnectionChip(status: ConnectionStatus, modifier: Modifier = Modifier) {
    val colors = LocalStatusColors.current
    val (label, color) = when (status.state) {
        ConnectionState.CONNECTED -> "Connected" to colors.busy
        ConnectionState.CONNECTING -> "Connecting" to colors.attention
        ConnectionState.AUTHENTICATING -> "Signing in" to colors.attention
        ConnectionState.DISCONNECTED -> "Offline" to colors.error
        ConnectionState.STOPPED -> "Stopped" to colors.quiet
    }
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(50),
        color = color.copy(alpha = 0.14f),
    ) {
        Row(
            Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(7.dp).background(color, CircleShape))
            Spacer(Modifier.size(6.dp))
            Text(label, style = MaterialTheme.typography.labelMedium, color = color)
        }
    }
}

fun AttentionKind.headline(): String = when (this) {
    AttentionKind.CHOICE -> "Choose an option"
    AttentionKind.CONFIRM -> "Confirmation needed"
    AttentionKind.CONTINUE -> "Waiting to continue"
    AttentionKind.QUESTION -> "Question"
    AttentionKind.IDLE -> "Finished, waiting for you"
}

/**
 * Shows what a pane is asking, with one large button per option so it
 * can be answered with a single tap.
 */
@Composable
fun AttentionCard(
    attention: Attention,
    enabled: Boolean,
    onOption: (Int) -> Unit,
    modifier: Modifier = Modifier,
    showContext: Boolean = true,
) {
    val statusColors = LocalStatusColors.current
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        tonalElevation = 2.dp,
    ) {
        Column(Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(8.dp).background(statusColors.attention, CircleShape))
                Spacer(Modifier.size(8.dp))
                Text(
                    attention.kind.headline().uppercase(),
                    style = MaterialTheme.typography.labelMedium,
                    color = statusColors.attention,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = 0.8.sp,
                )
            }
            Spacer(Modifier.height(8.dp))
            Text(
                attention.prompt,
                style = MaterialTheme.typography.titleMedium,
                maxLines = 4,
                overflow = TextOverflow.Ellipsis,
            )
            val context = attention.context.filter { it != attention.prompt }
            if (showContext && context.isNotEmpty() && attention.kind != AttentionKind.IDLE) {
                Spacer(Modifier.height(8.dp))
                val terminal = LocalTerminalColors.current
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = terminal.background,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        context.takeLast(5).joinToString("\n").forTerminalDisplay(),
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = TerminalFont,
                        color = terminal.foreground,
                        maxLines = 5,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (attention.options.isNotEmpty()) {
                Spacer(Modifier.height(12.dp))
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    attention.options.forEachIndexed { index, option ->
                        val content: @Composable () -> Unit = {
                            Text(
                                option.label,
                                modifier = Modifier.fillMaxWidth(),
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        val buttonModifier = Modifier.fillMaxWidth().height(52.dp)
                        val padding = ButtonDefaults.ContentPadding
                        when {
                            option.selected -> Button(
                                onClick = { onOption(index) },
                                enabled = enabled,
                                modifier = buttonModifier,
                                contentPadding = padding,
                            ) { content() }
                            index == 0 && attention.options.none { it.selected } -> FilledTonalButton(
                                onClick = { onOption(index) },
                                enabled = enabled,
                                modifier = buttonModifier,
                                contentPadding = padding,
                            ) { content() }
                            else -> OutlinedButton(
                                onClick = { onOption(index) },
                                enabled = enabled,
                                modifier = buttonModifier,
                                contentPadding = padding,
                            ) { content() }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun HostKeyDialog(request: HostKeyRequest, onAnswer: (Boolean) -> Unit) {
    AlertDialog(
        onDismissRequest = {},
        title = { Text("Trust ${request.profileName}?") },
        text = {
            Column {
                Text(
                    "This is the first connection to this computer. Check that the " +
                        "fingerprint matches the computer's host key before trusting it.",
                    style = MaterialTheme.typography.bodyMedium,
                )
                Spacer(Modifier.height(12.dp))
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHighest,
                ) {
                    Text(
                        request.message,
                        modifier = Modifier.padding(10.dp),
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = TerminalFont,
                    )
                }
            }
        },
        confirmButton = { TextButton(onClick = { onAnswer(true) }) { Text("Trust") } },
        dismissButton = { TextButton(onClick = { onAnswer(false) }) { Text("Reject") } },
    )
}

@Composable
fun SectionHeader(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        modifier = modifier.padding(top = 20.dp, bottom = 8.dp),
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

/** Formats the time since [epochMs] compactly, e.g. "now", "5m", "2h" */
fun ago(epochMs: Long, now: Long = System.currentTimeMillis()): String {
    if (epochMs <= 0) return ""
    val seconds = ((now - epochMs) / 1000).coerceAtLeast(0)
    return when {
        seconds < 10 -> "now"
        seconds < 60 -> "${seconds}s"
        seconds < 3600 -> "${seconds / 60}m"
        seconds < 86400 -> "${seconds / 3600}h"
        else -> "${seconds / 86400}d"
    }
}

/** Placeholders to collect from while a computer has no live session */
val StoppedStatusFlow: StateFlow<ConnectionStatus> =
    MutableStateFlow(ConnectionStatus(ConnectionState.STOPPED, null, null))
val NoPanesFlow: StateFlow<List<PaneSummary>> = MutableStateFlow(emptyList())
val NoScreenFlow: StateFlow<PaneScreen?> = MutableStateFlow(null)
