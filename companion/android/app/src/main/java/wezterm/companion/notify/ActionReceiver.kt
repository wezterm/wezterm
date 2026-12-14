package wezterm.companion.notify

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.app.RemoteInput
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import wezterm.companion.CompanionApp
import wezterm.companion.service.HostSession

/** Handles the option buttons and inline replies of attention notifications. */
class ActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext as CompanionApp
        val profileId = intent.getStringExtra(EXTRA_PROFILE_ID) ?: return
        val paneId = intent.getLongExtra(EXTRA_PANE_ID, -1).takeIf { it >= 0 }?.toULong() ?: return

        val pending = goAsync()
        scope.launch {
            try {
                val session = app.sessions.session(profileId)
                    ?: throw IllegalStateException("Not connected to this computer")
                withTimeout(SEND_TIMEOUT_MS) {
                    when (intent.action) {
                        ACTION_OPTION -> session.chooseOption(
                            paneId,
                            intent.getStringExtra(EXTRA_SIGNATURE).orEmpty(),
                            intent.getIntExtra(EXTRA_OPTION_INDEX, -1),
                        )
                        ACTION_REPLY -> {
                            val text = RemoteInput.getResultsFromIntent(intent)
                                ?.getCharSequence(KEY_REPLY)?.toString()
                                ?: throw IllegalStateException("Empty reply")
                            session.sendText(paneId, text)
                        }
                    }
                }
                // The core will also report the attention as cleared; removing
                // the notification right away gives immediate feedback.
                app.notifier.cancelAttention(profileId, paneId)
            } catch (e: Exception) {
                Log.w(TAG, "notification action failed", e)
                app.notifier.showActionFailed(profileId, paneId, HostSession.describe(e))
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        private const val TAG = "ActionReceiver"
        private const val SEND_TIMEOUT_MS = 8_000L
        const val ACTION_OPTION = "wezterm.companion.action.OPTION"
        const val ACTION_REPLY = "wezterm.companion.action.REPLY"
        const val EXTRA_PROFILE_ID = "profile_id"
        const val EXTRA_PANE_ID = "pane_id"
        const val EXTRA_SIGNATURE = "signature"
        const val EXTRA_OPTION_INDEX = "option_index"
        const val KEY_REPLY = "reply"

        private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    }
}
