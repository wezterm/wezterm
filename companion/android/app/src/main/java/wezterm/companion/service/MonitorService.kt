package wezterm.companion.service

import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.os.Build
import android.net.Network
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleService
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch
import wezterm.companion.CompanionApp
import wezterm.companion.core.ConnectionState
import wezterm.companion.notify.Notifier

/**
 * Foreground service that keeps the SSH connections open while the app
 * is in the background, so that prompts can be relayed as notifications.
 */
class MonitorService : LifecycleService() {
    private val app get() = application as CompanionApp
    private var networkCallback: ConnectivityManager.NetworkCallback? = null

    override fun onCreate() {
        super.onCreate()
        ServiceCompat.startForeground(
            this,
            Notifier.SERVICE_NOTIFICATION_ID,
            app.notifier.serviceNotification(hosts = 0, connected = 0, attention = 0),
            // The special use type exists from Android 14; before that the
            // manifest declaration is all that's needed
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            } else {
                0
            },
        )

        lifecycleScope.launch {
            combine(app.profiles.profiles, app.settings.values) { profiles, settings ->
                profiles to settings.monitoring
            }.collect { (profiles, monitoring) ->
                val enabled = profiles.filter { it.enabled && it.isComplete }
                if (!monitoring || enabled.isEmpty()) {
                    Log.i(TAG, "nothing to monitor; stopping")
                    stopSelf()
                } else {
                    app.sessions.sync(profiles)
                }
            }
        }

        lifecycleScope.launch { keepServiceNotificationUpdated() }
        registerNetworkCallback()
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    private suspend fun keepServiceNotificationUpdated() {
        app.sessions.sessions.flatMapLatest { sessions ->
            if (sessions.isEmpty()) {
                flowOf(Triple(0, 0, 0))
            } else {
                combine(sessions.values.map { s -> combine(s.status, s.panes) { st, p -> st to p } }) { all ->
                    val connected = all.count { it.first.state == ConnectionState.CONNECTED }
                    val attention = all.sumOf { (_, panes) -> panes.count { it.attention != null } }
                    Triple(all.size, connected, attention)
                }
            }
        }.collect { (hosts, connected, attention) ->
            app.notifier.updateServiceNotification(hosts, connected, attention)
        }
    }

    private fun registerNetworkCallback() {
        val connectivity = getSystemService(ConnectivityManager::class.java)
        val callback = object : ConnectivityManager.NetworkCallback() {
            /** The default network we last saw; touched only on the callback thread */
            private var current: Network? = null

            override fun onAvailable(network: Network) {
                val previous = current
                current = network
                if (previous != null && previous != network) {
                    // Connections made over the old network are usually dead,
                    // but it can take a while to notice
                    Log.i(TAG, "default network changed; reconnecting")
                    app.sessions.reconnectAll()
                } else {
                    app.sessions.retryAll()
                }
            }
        }
        connectivity.registerDefaultNetworkCallback(callback)
        networkCallback = callback
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        super.onStartCommand(intent, flags, startId)
        return START_STICKY
    }

    override fun onDestroy() {
        networkCallback?.let {
            getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it)
        }
        app.sessions.closeAll()
        super.onDestroy()
    }

    companion object {
        private const val TAG = "MonitorService"

        /** Starts monitoring if it is enabled and there is something to monitor */
        fun startIfNeeded(context: Context) {
            val app = context.applicationContext as CompanionApp
            val wanted = app.settings.values.value.monitoring &&
                app.profiles.profiles.value.any { it.enabled && it.isComplete }
            if (wanted) {
                ContextCompat.startForegroundService(context, Intent(context, MonitorService::class.java))
            }
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, MonitorService::class.java))
        }
    }
}
