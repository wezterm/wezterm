package wezterm.companion.ui

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.ChecksSdkIntAtLeast
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.core.content.edit
import androidx.core.net.toUri
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import wezterm.companion.CompanionApp

/**
 * From Android 17, apps need a runtime permission to open connections to
 * addresses on the local network, which is where most computers are.
 * Without it, connecting to the computer simply times out.
 */
object LocalNetwork {
    @ChecksSdkIntAtLeast(api = Build.VERSION_CODES.CINNAMON_BUN)
    fun isRequired(): Boolean = Build.VERSION.SDK_INT >= Build.VERSION_CODES.CINNAMON_BUN

    fun isGranted(context: Context): Boolean =
        !isRequired() || ContextCompat.checkSelfPermission(
            context, Manifest.permission.ACCESS_LOCAL_NETWORK,
        ) == PackageManager.PERMISSION_GRANTED
}

@Stable
class LocalNetworkAccess internal constructor(
    private val context: Context,
    private val granted: () -> Boolean,
    private val launch: () -> Unit,
) {
    val isGranted: Boolean get() = granted()

    /** Asks for the permission, or opens the app's settings once the system no longer asks */
    fun request() {
        if (!LocalNetwork.isRequired() || isGranted) return
        val activity = context.findActivity()
        val asked = askedBefore(context)
        if (asked && activity != null &&
            !activity.shouldShowRequestPermissionRationale(Manifest.permission.ACCESS_LOCAL_NETWORK)
        ) {
            context.startActivity(
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                    .setData("package:${context.packageName}".toUri())
            )
        } else {
            launch()
        }
    }

    companion object {
        private const val PREFS = "permissions"
        private const val ASKED = "local_network_asked"

        fun askedBefore(context: Context): Boolean =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(ASKED, false)

        internal fun markAsked(context: Context) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit { putBoolean(ASKED, true) }
        }
    }
}

/** Tracks the local network permission, re-reading it whenever the screen resumes */
@Composable
fun rememberLocalNetworkAccess(): LocalNetworkAccess {
    val context = LocalContext.current
    var version by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { version++ }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        version++
    }
    val current = version
    val access = remember(current) {
        val granted = LocalNetwork.isGranted(context)
        LocalNetworkAccess(
            context = context,
            granted = { granted },
            launch = {
                LocalNetworkAccess.markAsked(context)
                if (LocalNetwork.isRequired()) {
                    launcher.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
                }
            },
        )
    }
    // Granted here or in the system settings: connect now rather than
    // at the next retry, which may be a minute away
    var wasGranted by remember { mutableStateOf(access.isGranted) }
    LaunchedEffect(access.isGranted) {
        if (access.isGranted && !wasGranted) {
            (context.applicationContext as CompanionApp).sessions.retryAll()
        }
        wasGranted = access.isGranted
    }
    return access
}

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}
