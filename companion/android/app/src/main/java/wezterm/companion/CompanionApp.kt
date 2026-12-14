package wezterm.companion

import android.app.Application
import wezterm.companion.data.AppSettings
import wezterm.companion.data.ProfileStore
import wezterm.companion.notify.Notifier
import wezterm.companion.service.SessionRegistry

class CompanionApp : Application() {
    lateinit var profiles: ProfileStore
        private set
    lateinit var settings: AppSettings
        private set
    lateinit var notifier: Notifier
        private set
    lateinit var sessions: SessionRegistry
        private set

    override fun onCreate() {
        super.onCreate()
        instance = this
        wezterm.companion.core.initLogging()
        profiles = ProfileStore(this)
        settings = AppSettings(this)
        notifier = Notifier(this)
        sessions = SessionRegistry(this)
    }

    companion object {
        lateinit var instance: CompanionApp
            private set
    }
}
