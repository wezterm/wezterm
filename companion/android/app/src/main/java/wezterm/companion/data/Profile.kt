package wezterm.companion.data

import kotlinx.serialization.Serializable
import java.util.UUID

/** A computer to connect to. Secret fields are encrypted with [SecretBox]. */
@Serializable
data class Profile(
    val id: String = UUID.randomUUID().toString(),
    val name: String = "",
    val host: String = "",
    val port: Int = 22,
    val username: String = "",
    val encryptedPrivateKey: String? = null,
    val encryptedPassphrase: String? = null,
    /** OpenSSH certificate for the key; public information */
    val certificate: String? = null,
    val encryptedPassword: String? = null,
    /** Empty means auto-detect */
    val remoteWeztermPath: String = "",
    val preferMux: Boolean = false,
    val enabled: Boolean = true,
    /** Seconds of quiet after activity before notifying; 0 disables */
    val idleAfterSecs: Int = DEFAULT_IDLE_SECS,
    /** Hold notifications while typing at the computer; 0 disables */
    val suppressWhenActiveSecs: Int = DEFAULT_SUPPRESS_SECS,
) {
    val displayName: String
        get() = name.ifBlank { if (username.isBlank()) host else "$username@$host" }

    /** True if every setting needed to connect is present */
    val isComplete: Boolean
        get() = host.isNotBlank() && username.isNotBlank() && encryptedPrivateKey != null

    /** Settings that require a new connection when they change */
    fun connectionKey(): List<Any?> = listOf(
        host, port, username, encryptedPrivateKey, encryptedPassphrase, certificate,
        encryptedPassword, remoteWeztermPath, preferMux, idleAfterSecs, suppressWhenActiveSecs,
    )

    companion object {
        const val DEFAULT_IDLE_SECS = 30
        const val DEFAULT_SUPPRESS_SECS = 120
    }
}
