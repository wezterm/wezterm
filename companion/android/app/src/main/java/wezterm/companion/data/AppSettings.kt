package wezterm.companion.data

import android.content.Context
import androidx.core.content.edit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** App-wide preferences. */
class AppSettings(context: Context) {
    data class Values(
        /** Master switch for the background monitoring service */
        val monitoring: Boolean = true,
        val startOnBoot: Boolean = true,
        val notifyOnBell: Boolean = true,
        /** Show terminal text soft-wrapped instead of scrolling sideways */
        val wrapLines: Boolean = false,
    )

    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    private val _values = MutableStateFlow(read())
    val values: StateFlow<Values> = _values.asStateFlow()

    private fun read() = Values(
        monitoring = prefs.getBoolean(MONITORING, true),
        startOnBoot = prefs.getBoolean(START_ON_BOOT, true),
        notifyOnBell = prefs.getBoolean(NOTIFY_ON_BELL, true),
        wrapLines = prefs.getBoolean(WRAP_LINES, false),
    )

    fun update(transform: (Values) -> Values) {
        val updated = transform(_values.value)
        prefs.edit {
            putBoolean(MONITORING, updated.monitoring)
            putBoolean(START_ON_BOOT, updated.startOnBoot)
            putBoolean(NOTIFY_ON_BELL, updated.notifyOnBell)
            putBoolean(WRAP_LINES, updated.wrapLines)
        }
        _values.value = updated
    }

    private companion object {
        const val MONITORING = "monitoring"
        const val START_ON_BOOT = "start_on_boot"
        const val NOTIFY_ON_BELL = "notify_on_bell"
        const val WRAP_LINES = "wrap_lines"
    }
}
