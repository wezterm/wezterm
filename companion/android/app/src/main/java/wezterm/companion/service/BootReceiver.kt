package wezterm.companion.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import wezterm.companion.CompanionApp

/** Resumes monitoring after a reboot or an app update. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> {
                val app = context.applicationContext as CompanionApp
                if (app.settings.values.value.startOnBoot) {
                    MonitorService.startIfNeeded(context)
                }
            }
        }
    }
}
