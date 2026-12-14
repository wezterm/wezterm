package wezterm.companion.service

import android.util.Log
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import wezterm.companion.CompanionApp
import wezterm.companion.data.Profile
import java.util.UUID
import kotlin.time.Duration.Companion.minutes

/** A pending "do you trust this host key?" question for the user. */
data class HostKeyRequest(
    val id: String,
    val profileId: String,
    val profileName: String,
    val message: String,
    internal val answer: CompletableDeferred<Boolean>,
)

/**
 * Owns the [HostSession]s for the enabled profiles. Sessions only exist
 * while the monitoring service runs.
 */
class SessionRegistry(private val app: CompanionApp) {
    private val _sessions = MutableStateFlow<Map<String, HostSession>>(emptyMap())
    val sessions: StateFlow<Map<String, HostSession>> = _sessions.asStateFlow()

    private val _hostKeyRequests = MutableStateFlow<List<HostKeyRequest>>(emptyList())
    val hostKeyRequests: StateFlow<List<HostKeyRequest>> = _hostKeyRequests.asStateFlow()

    fun session(profileId: String): HostSession? = _sessions.value[profileId]

    /** Brings the sessions in line with the profiles */
    @Synchronized
    fun sync(profiles: List<Profile>) {
        val wanted = profiles.filter { it.enabled && it.isComplete }.associateBy { it.id }
        val current = _sessions.value
        val next = mutableMapOf<String, HostSession>()
        for ((id, session) in current) {
            val profile = wanted[id]
            if (profile != null && profile.connectionKey() == session.profile.connectionKey()) {
                next[id] = session
            } else {
                Log.i(TAG, "closing session for ${session.profile.displayName}")
                session.close()
            }
        }
        for ((id, profile) in wanted) {
            if (id !in next) {
                Log.i(TAG, "opening session for ${profile.displayName}")
                try {
                    next[id] = HostSession(profile, app).also { it.start() }
                } catch (e: Exception) {
                    Log.e(TAG, "cannot start session for ${profile.displayName}", e)
                }
            }
        }
        _sessions.value = next
    }

    @Synchronized
    fun closeAll() {
        _sessions.value.values.forEach { it.close() }
        _sessions.value = emptyMap()
        _hostKeyRequests.value.forEach { it.answer.complete(false) }
    }

    /** Drops all connections and connects again, e.g. after a network switch */
    fun reconnectAll() {
        _sessions.value.values.forEach { it.reconnectNow() }
    }

    /** Lets computers that are waiting to retry connect right away */
    fun retryAll() {
        _sessions.value.values.forEach { it.retryNow() }
    }

    /**
     * Asks the user whether to trust a host key. Called on a Rust thread,
     * which blocks until the user answers (or gives up after a while).
     */
    fun requestHostKeyDecision(profile: Profile, message: String): Boolean {
        val request = HostKeyRequest(
            id = UUID.randomUUID().toString(),
            profileId = profile.id,
            profileName = profile.displayName,
            message = message,
            answer = CompletableDeferred(),
        )
        _hostKeyRequests.update { it + request }
        app.notifier.showHostKeyRequest(profile)
        return try {
            runBlocking { withTimeoutOrNull(10.minutes) { request.answer.await() } } ?: false
        } finally {
            _hostKeyRequests.update { list -> list.filterNot { it.id == request.id } }
            app.notifier.cancelHostKeyRequest(profile.id)
        }
    }

    fun answerHostKey(requestId: String, trust: Boolean) {
        _hostKeyRequests.value.find { it.id == requestId }?.answer?.complete(trust)
    }

    private companion object {
        const val TAG = "SessionRegistry"
    }
}
