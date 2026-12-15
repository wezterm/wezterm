package wezterm.companion.notify

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.net.toUri
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.RemoteInput
import wezterm.companion.R
import wezterm.companion.core.AlertKind
import wezterm.companion.core.Attention
import wezterm.companion.core.AttentionKind
import wezterm.companion.core.PaneAlert
import wezterm.companion.data.Profile
import wezterm.companion.ui.MainActivity
import java.util.concurrent.ConcurrentHashMap

/** Posts and cancels the app's notifications. */
class Notifier(private val context: Context) {
    private val manager = NotificationManagerCompat.from(context)
    /** Signature of the attention currently shown, per pane */
    private val shown = ConcurrentHashMap<NotificationKey, String>()

    /** Notifications are addressed by tag (kind + profile) and id (pane) */
    data class NotificationKey(val tag: String, val id: Int)

    init {
        val channels = listOf(
            NotificationChannel(
                CHANNEL_DECISIONS, "Decisions", NotificationManager.IMPORTANCE_HIGH,
            ).apply { description = "A program is waiting for you to choose or answer" },
            NotificationChannel(
                CHANNEL_UPDATES, "Finished tasks", NotificationManager.IMPORTANCE_DEFAULT,
            ).apply { description = "A busy terminal went quiet, e.g. an agent finished its task" },
            NotificationChannel(
                CHANNEL_ALERTS, "Terminal alerts", NotificationManager.IMPORTANCE_DEFAULT,
            ).apply { description = "Notifications and bells sent by terminal programs" },
            NotificationChannel(
                CHANNEL_SERVICE, "Monitoring", NotificationManager.IMPORTANCE_MIN,
            ).apply {
                description = "Shown while connections are kept open"
                setShowBadge(false)
            },
        )
        context.getSystemService(NotificationManager::class.java).createNotificationChannels(channels)
    }

    /** Works on every API level, and reflects the user's app-level switch */
    private fun canNotify(): Boolean = manager.areNotificationsEnabled()

    private fun notify(key: NotificationKey, notification: Notification) {
        if (canNotify()) {
            try {
                manager.notify(key.tag, key.id, notification)
            } catch (e: SecurityException) {
                // Permission revoked between the check and the call
            }
        }
    }

    private fun openPaneIntent(profileId: String, paneId: ULong?): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or
                Intent.FLAG_ACTIVITY_SINGLE_TOP
            putExtra(MainActivity.EXTRA_PROFILE_ID, profileId)
            paneId?.let { putExtra(MainActivity.EXTRA_PANE_ID, it.toLong()) }
        }
        // A distinct data URI per target keeps the PendingIntents apart
        intent.data = "wezterm-companion://open/$profileId/${paneId ?: ""}".toUri()
        return PendingIntent.getActivity(
            context,
            0,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    /**
     * Shows what a pane asks of the user. [location] says where the pane
     * is, e.g. "Tab 1 · left · stefan_agent", when it is known.
     */
    fun showAttention(profile: Profile, attention: Attention, location: String?) {
        val key = attentionKey(profile.id, attention.paneId)
        if (shown[key] == attention.signature) {
            return
        }
        shown[key] = attention.signature

        // A collapsed notification shows one line of title and one of
        // text, so the title says where and the text says what is asked;
        // the buttons show that it's a decision
        val where = location ?: attention.paneTitle.ifBlank { "Pane ${attention.paneId}" }
        val text = if (attention.kind == AttentionKind.IDLE) "Finished: ${attention.prompt}" else attention.prompt
        val replyAction = if (attention.acceptsText) replyAction(profile.id, attention) else null
        val maxOptions = if (replyAction != null) MAX_ACTIONS - 1 else MAX_ACTIONS
        val buttons = attention.options.take(maxOptions)
        // Notification buttons get only a few words before they are cut
        // off, so spell the options out in the text when they don't fit
        val spellOut = attention.options.size > buttons.size ||
            buttons.any { it.label.length > SHORT_LABEL }
        val lines = buildList {
            if (attention.kind == AttentionKind.IDLE) add("Finished, waiting for you.")
            addAll(attention.context.takeLast(MAX_CONTEXT_LINES))
            if (lastOrNull() != attention.prompt) add(attention.prompt)
            if (spellOut) attention.options.forEachIndexed { i, o -> add(numbered(i, o.label)) }
        }
        val body = lines.joinToString("\n")

        val builder = NotificationCompat.Builder(
            context,
            if (attention.kind == AttentionKind.IDLE) CHANNEL_UPDATES else CHANNEL_DECISIONS,
        )
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(where)
            .setContentText(text)
            .setSubText(computerName(profile))
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setContentIntent(openPaneIntent(profile.id, attention.paneId))
            .setCategory(NotificationCompat.CATEGORY_REMINDER)
            .setPriority(
                if (attention.kind == AttentionKind.IDLE) NotificationCompat.PRIORITY_DEFAULT
                else NotificationCompat.PRIORITY_HIGH
            )
            .setAutoCancel(true)
            .setWhen(attention.detectedAtMs.toLong())
            .setShowWhen(true)
            .setGroup(profile.id)

        buttons.forEachIndexed { index, option ->
            val intent = Intent(context, ActionReceiver::class.java).apply {
                action = ActionReceiver.ACTION_OPTION
                putExtra(ActionReceiver.EXTRA_PROFILE_ID, profile.id)
                putExtra(ActionReceiver.EXTRA_PANE_ID, attention.paneId.toLong())
                putExtra(ActionReceiver.EXTRA_SIGNATURE, attention.signature)
                putExtra(ActionReceiver.EXTRA_OPTION_INDEX, index)
                data = "wezterm-companion://option/${profile.id}/${attention.paneId}/$index".toUri()
            }
            val pending = PendingIntent.getBroadcast(
                context, 0, intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            val label = if (spellOut) numbered(index, option.label) else option.label
            builder.addAction(0, shortLabel(label), pending)
        }
        replyAction?.let(builder::addAction)
        notify(key, builder.build())
    }

    /**
     * The computer's name for the notification header, when there is more
     * than one computer to tell apart. The header shares its row with the
     * title, so it is left out when it adds nothing.
     */
    private fun computerName(profile: Profile): String? {
        val app = context.applicationContext as wezterm.companion.CompanionApp
        return profile.displayName.takeIf { app.profiles.profiles.value.size > 1 }
    }

    private fun replyAction(profileId: String, attention: Attention): NotificationCompat.Action {
        val intent = Intent(context, ActionReceiver::class.java).apply {
            action = ActionReceiver.ACTION_REPLY
            putExtra(ActionReceiver.EXTRA_PROFILE_ID, profileId)
            putExtra(ActionReceiver.EXTRA_PANE_ID, attention.paneId.toLong())
            data = "wezterm-companion://reply/$profileId/${attention.paneId}".toUri()
        }
        val pending = PendingIntent.getBroadcast(
            context, 0, intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
        )
        val input = RemoteInput.Builder(ActionReceiver.KEY_REPLY)
            .setLabel("Reply to the terminal")
            .build()
        return NotificationCompat.Action.Builder(0, "Reply", pending)
            .addRemoteInput(input)
            .setAllowGeneratedReplies(false)
            .build()
    }

    /** Replaces an attention notification with an error, e.g. a failed send */
    fun showActionFailed(profileId: String, paneId: ULong, message: String) {
        val key = attentionKey(profileId, paneId)
        shown.remove(key)
        val notification = NotificationCompat.Builder(context, CHANNEL_DECISIONS)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("Couldn't send to the terminal")
            .setContentText(message)
            .setStyle(NotificationCompat.BigTextStyle().bigText(message))
            .setContentIntent(openPaneIntent(profileId, paneId))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .build()
        notify(key, notification)
    }

    fun cancelAttention(profileId: String, paneId: ULong) {
        val key = attentionKey(profileId, paneId)
        shown.remove(key)
        manager.cancel(key.tag, key.id)
    }

    fun cancelAllFor(profileId: String) {
        for (key in shown.keys.toList()) {
            if (key.tag == attentionTag(profileId)) {
                shown.remove(key)
                manager.cancel(key.tag, key.id)
            }
        }
        cancelHostKeyRequest(profileId)
    }

    fun showAlert(profile: Profile, alert: PaneAlert, location: String?) {
        val settings = (context.applicationContext as wezterm.companion.CompanionApp).settings.values.value
        if (alert.kind == AlertKind.BELL && !settings.notifyOnBell) {
            return
        }
        val where = location ?: alert.paneTitle.ifBlank { "Pane ${alert.paneId}" }
        val title = when (alert.kind) {
            AlertKind.BELL -> where
            AlertKind.TOAST -> listOfNotNull(alert.title?.takeIf { it.isNotBlank() }, where).joinToString(" · ")
        }
        val text = when (alert.kind) {
            AlertKind.BELL -> "The terminal rang the bell"
            AlertKind.TOAST -> alert.body
        }
        val notification = NotificationCompat.Builder(context, CHANNEL_ALERTS)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(title)
            .setContentText(text)
            .setSubText(computerName(profile))
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setContentIntent(openPaneIntent(profile.id, alert.paneId))
            .setAutoCancel(true)
            .setGroup(profile.id)
            .build()
        notify(NotificationKey("alert:${profile.id}", alert.paneId.toInt()), notification)
    }

    fun showHostKeyRequest(profile: Profile) {
        val notification = NotificationCompat.Builder(context, CHANNEL_DECISIONS)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("Verify ${profile.displayName}")
            .setContentText("The host key of this computer is not trusted yet. Tap to review it.")
            .setContentIntent(openPaneIntent(profile.id, null))
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .build()
        notify(NotificationKey("hostkey:${profile.id}", 0), notification)
    }

    fun cancelHostKeyRequest(profileId: String) = manager.cancel("hostkey:$profileId", 0)

    fun serviceNotification(hosts: Int, connected: Int, attention: Int): Notification {
        val text = when {
            hosts == 0 -> "Starting"
            attention > 0 -> "$attention ${if (attention == 1) "pane needs" else "panes need"} you"
            connected == hosts -> "Watching $hosts ${if (hosts == 1) "computer" else "computers"}"
            else -> "Connected to $connected of $hosts computers"
        }
        val open = PendingIntent.getActivity(
            context, 0,
            Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(context, CHANNEL_SERVICE)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("WezTerm Companion")
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .setSilent(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .build()
    }

    fun updateServiceNotification(hosts: Int, connected: Int, attention: Int) {
        if (canNotify()) {
            try {
                manager.notify(SERVICE_NOTIFICATION_ID, serviceNotification(hosts, connected, attention))
            } catch (e: SecurityException) {
                // Permission revoked between the check and the call
            }
        }
    }

    /** "2. Add tests", unless the label already carries its number */
    private fun numbered(index: Int, label: String): String =
        if (label.firstOrNull()?.isDigit() == true) label else "${index + 1}. $label"

    private fun shortLabel(label: String): String =
        if (label.length <= MAX_LABEL) label else label.take(MAX_LABEL - 1).trimEnd() + "…"

    companion object {
        const val CHANNEL_DECISIONS = "decisions"
        const val CHANNEL_UPDATES = "updates"
        const val CHANNEL_ALERTS = "alerts"
        const val CHANNEL_SERVICE = "service"
        const val SERVICE_NOTIFICATION_ID = 1
        private const val MAX_ACTIONS = 3
        private const val MAX_LABEL = 28
        /** Roughly what fits on a button when three share the row */
        private const val SHORT_LABEL = 12
        private const val MAX_CONTEXT_LINES = 6

        private fun attentionTag(profileId: String) = "attention:$profileId"

        fun attentionKey(profileId: String, paneId: ULong) =
            NotificationKey(attentionTag(profileId), paneId.toInt())
    }
}
