package wezterm.companion.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import androidx.navigation.toRoute
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.serialization.Serializable
import wezterm.companion.CompanionApp
import wezterm.companion.service.MonitorService
import wezterm.companion.ui.theme.CompanionTheme

@Serializable
object HomeRoute

@Serializable
data class PaneRoute(val profileId: String, val paneId: Long)

/** Edit a profile; a null id creates a new one */
@Serializable
data class ProfileRoute(val profileId: String? = null)

@Serializable
object SettingsRoute

class MainActivity : ComponentActivity() {
    /** A pane to open, from a notification tap */
    private val pendingOpen = MutableStateFlow<PaneRoute?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        handleIntent(intent)
        setContent {
            CompanionTheme {
                AppContent(pendingOpen)
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        MonitorService.startIfNeeded(this)
    }

    private fun handleIntent(intent: Intent?) {
        val profileId = intent?.getStringExtra(EXTRA_PROFILE_ID) ?: return
        val paneId = intent.getLongExtra(EXTRA_PANE_ID, -1)
        if (paneId >= 0) {
            pendingOpen.value = PaneRoute(profileId, paneId)
        }
        intent.removeExtra(EXTRA_PROFILE_ID)
        intent.removeExtra(EXTRA_PANE_ID)
    }

    companion object {
        const val EXTRA_PROFILE_ID = "profile_id"
        const val EXTRA_PANE_ID = "pane_id"
    }
}

@Composable
private fun AppContent(pendingOpen: MutableStateFlow<PaneRoute?>) {
    val app = LocalContext.current.applicationContext as CompanionApp
    val nav = rememberNavController()
    val open by pendingOpen.collectAsStateWithLifecycle()
    val hostKeyRequests by app.sessions.hostKeyRequests.collectAsStateWithLifecycle()

    RequestNotificationPermission()

    LaunchedEffect(open) {
        open?.let {
            nav.navigate(it) { launchSingleTop = true }
            pendingOpen.value = null
        }
    }

    NavHost(navController = nav, startDestination = HomeRoute) {
        composable<HomeRoute> {
            HomeScreen(
                onOpenPane = { profileId, paneId -> nav.navigate(PaneRoute(profileId, paneId.toLong())) },
                onEditProfile = { nav.navigate(ProfileRoute(it)) },
                onAddProfile = { nav.navigate(ProfileRoute(null)) },
                onOpenSettings = { nav.navigate(SettingsRoute) },
            )
        }
        composable<PaneRoute> { entry ->
            val route = entry.toRoute<PaneRoute>()
            PaneScreen(
                profileId = route.profileId,
                paneId = route.paneId.toULong(),
                onBack = { nav.popBackStack() },
            )
        }
        composable<ProfileRoute> { entry ->
            val route = entry.toRoute<ProfileRoute>()
            ProfileEditScreen(profileId = route.profileId, onDone = { nav.popBackStack() })
        }
        composable<SettingsRoute> {
            SettingsScreen(onBack = { nav.popBackStack() })
        }
    }

    hostKeyRequests.firstOrNull()?.let { request ->
        HostKeyDialog(request) { trust -> app.sessions.answerHostKey(request.id, trust) }
    }
}

@Composable
private fun RequestNotificationPermission() {
    val context = LocalContext.current
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(Unit) {
        // Before Android 13 notifications don't need a runtime permission
        if (android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.TIRAMISU) return@LaunchedEffect
        val granted = ContextCompat.checkSelfPermission(
            context, Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
        if (!granted) {
            launcher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}
