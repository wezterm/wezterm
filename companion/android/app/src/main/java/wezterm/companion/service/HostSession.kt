package wezterm.companion.service

import android.os.Build
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withContext
import wezterm.companion.CompanionApp
import wezterm.companion.core.Attention
import wezterm.companion.core.CompanionListener
import wezterm.companion.core.ConnectionConfig
import wezterm.companion.core.ConnectionState
import wezterm.companion.core.ConnectionStatus
import wezterm.companion.core.HostConnection
import wezterm.companion.core.InputAction
import wezterm.companion.core.Key
import wezterm.companion.core.PaneAlert
import wezterm.companion.core.PaneScreen
import wezterm.companion.core.PaneSummary
import wezterm.companion.data.Profile
import wezterm.companion.data.SecretBox
import java.io.File

/**
 * The live connection to one computer. Receives events from the Rust
 * core (on its threads) and exposes them as state flows for the UI, and
 * as notifications.
 */
class HostSession(
    val profile: Profile,
    private val app: CompanionApp,
) : CompanionListener {
    private val _status = MutableStateFlow(ConnectionStatus(ConnectionState.STOPPED, null, null))
    val status: StateFlow<ConnectionStatus> = _status.asStateFlow()

    private val _panes = MutableStateFlow<List<PaneSummary>>(emptyList())
    val panes: StateFlow<List<PaneSummary>> = _panes.asStateFlow()

    private val _screen = MutableStateFlow<PaneScreen?>(null)
    /** The screen of the pane selected with [watch] */
    val screen: StateFlow<PaneScreen?> = _screen.asStateFlow()

    private val connection = HostConnection(buildConfig(), this)

    private fun buildConfig(): ConnectionConfig {
        val stage = File(app.noBackupFilesDir, "ssh-stage").apply { mkdirs() }
        val knownHosts = app.profiles.knownHostsFile(profile.id)
        return ConnectionConfig(
            host = profile.host.trim(),
            port = profile.port.toUShort(),
            username = profile.username.trim(),
            privateKey = profile.encryptedPrivateKey?.let(SecretBox::decrypt).orEmpty(),
            passphrase = profile.encryptedPassphrase?.let(SecretBox::decrypt),
            certificate = profile.certificate,
            password = profile.encryptedPassword?.let(SecretBox::decrypt),
            knownHostsPath = knownHosts.absolutePath,
            workDir = stage.absolutePath,
            remoteWeztermPath = profile.remoteWeztermPath.trim(),
            preferMux = profile.preferMux,
            clientName = "${Build.MANUFACTURER} ${Build.MODEL} (companion)",
            idleAfterSecs = profile.idleAfterSecs.coerceAtLeast(0).toUInt(),
            suppressWhenActiveSecs = profile.suppressWhenActiveSecs.coerceAtLeast(0).toUInt(),
        )
    }

    fun start() = connection.start()

    /** Drops the connection, if any, and connects again right away */
    fun reconnectNow() = connection.reconnectNow()

    /** Skips the wait before the next attempt; leaves a working connection alone */
    fun retryNow() = connection.retryNow()

    fun close() {
        connection.stop()
        connection.close()
        app.notifier.cancelAllFor(profile.id)
    }

    fun watch(paneId: ULong?) {
        if (paneId == null || _screen.value?.paneId != paneId) {
            _screen.value = null
        }
        connection.watchPane(paneId)
    }

    fun attentionFor(paneId: ULong): Attention? =
        _panes.value.find { it.paneId == paneId }?.attention

    suspend fun send(paneId: ULong, actions: List<InputAction>) = withContext(Dispatchers.IO) {
        connection.send(paneId, actions)
    }

    suspend fun sendText(paneId: ULong, text: String) =
        send(paneId, listOf(InputAction.Text(text), InputAction.Key(Key.ENTER)))

    /**
     * Picks an option of the attention identified by [signature]. Fails
     * if the screen has moved on, so that a stale notification button
     * never sends keys to a different prompt.
     */
    suspend fun chooseOption(paneId: ULong, signature: String, index: Int) {
        val attention = attentionFor(paneId)
        if (attention == null || attention.signature != signature) {
            throw StalePromptException()
        }
        val option = attention.options.getOrNull(index) ?: throw StalePromptException()
        send(paneId, option.actions)
    }

    // CompanionListener; called on Rust threads

    override fun onStatus(status: ConnectionStatus) {
        _status.value = status
        if (status.state != ConnectionState.CONNECTED) {
            _panes.value = emptyList()
        }
    }

    override fun verifyHostKey(message: String): Boolean =
        app.sessions.requestHostKeyDecision(profile, message)

    override fun onPanes(panes: List<PaneSummary>) {
        _panes.value = panes
    }

    override fun onScreen(screen: PaneScreen) {
        _screen.value = screen
    }

    override fun onAttention(attention: Attention) {
        Log.i(TAG, "${profile.displayName}: pane ${attention.paneId} needs attention: ${attention.kind}")
        // Make sure option lookups see the attention even before the
        // next pane summary arrives
        _panes.update { list ->
            list.map { if (it.paneId == attention.paneId) it.copy(attention = attention) else it }
        }
        app.notifier.showAttention(profile, attention, _panes.value.locationOf(attention.paneId))
    }

    override fun onAttentionCleared(paneId: ULong) {
        app.notifier.cancelAttention(profile.id, paneId)
    }

    override fun onAlert(alert: PaneAlert) {
        app.notifier.showAlert(profile, alert, _panes.value.locationOf(alert.paneId))
    }

    class StalePromptException : Exception("This prompt is no longer on screen")

    companion object {
        private const val TAG = "HostSession"

        fun describe(e: Throwable): String = e.message ?: e.toString()
    }
}
