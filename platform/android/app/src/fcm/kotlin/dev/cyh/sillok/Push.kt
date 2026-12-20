package dev.cyh.sillok

import android.annotation.SuppressLint
import android.content.Context
import androidx.core.content.edit
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import com.google.firebase.installations.FirebaseInstallations
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.tasks.await

/** Optional client configuration. No device registration until the user requests wake hints. */
object Push {
    val available = listOf(
        BuildConfig.FIREBASE_PROJECT, BuildConfig.FIREBASE_APP,
        BuildConfig.FIREBASE_SENDER, BuildConfig.FIREBASE_API_KEY
    ).all { it.isNotBlank() }

    private fun prefs(app: Sillok) = app.getSharedPreferences("wake", Context.MODE_PRIVATE)
    fun enabled(app: Sillok) = available && prefs(app).getBoolean("enabled", false)

    @Synchronized
    private fun start(app: Sillok): FirebaseMessaging {
        if (FirebaseApp.getApps(app).isEmpty()) {
            val options = FirebaseOptions.Builder()
                .setProjectId(BuildConfig.FIREBASE_PROJECT)
                .setApplicationId(BuildConfig.FIREBASE_APP)
                .setGcmSenderId(BuildConfig.FIREBASE_SENDER)
                .setApiKey(BuildConfig.FIREBASE_API_KEY).build()
            FirebaseApp.initializeApp(app, options)
        }
        return FirebaseMessaging.getInstance()
    }

    fun initialize(app: Sillok) {
        if (enabled(app)) start(app)
    }

    private val registration = Mutex()

    /** A registration can change while the vault is locked. Keep only a retry marker until unlock. */
    @Synchronized
    fun changed(app: Sillok) {
        if (!enabled(app)) return
        prefs(app).edit { putLong("pending", android.os.SystemClock.elapsedRealtimeNanos()) }
        resume(app)
    }

    fun resume(app: Sillok) {
        if (enabled(app) && prefs(app).contains("pending")) {
            Reconcile.enqueue(app, sync = true, refreshToken = true)
        }
    }

    // Calling register() from onRegistered's worker would trigger another callback.
    suspend fun registerIfEnabled(app: Sillok) = registration.withLock {
        if (!enabled(app)) return@withLock
        val store = prefs(app)
        val pending = store.getLong("pending", 0)
        app.core.push(false, FirebaseInstallations.getInstance().id.await())
        // Clear only a confirmed upload. A newer callback may have arrived during the request.
        synchronized(this) {
            if (store.getLong("pending", 0) == pending) store.edit { remove("pending") }
        }
    }

    suspend fun change(app: Sillok, enabled: Boolean) = registration.withLock {
        if (!available || enabled == Push.enabled(app)) return@withLock
        val service = start(app)
        if (enabled) {
            service.register().await()
            try {
                app.core.push(false, FirebaseInstallations.getInstance().id.await())
            } catch (error: Exception) {
                // Auto-init is still off. Request provider cleanup even if the operation was cancelled.
                service.unregister()
                throw error
            }
            prefs(app).edit { putBoolean("enabled", true) }
            service.isAutoInitEnabled = true
        } else {
            app.core.push(false, null)
            service.isAutoInitEnabled = false
            prefs(app).edit {
                putBoolean("enabled", false)
                remove("pending")
            }
            service.unregister().await()
        }
    }
}

// Lint still checks for onNewToken. The current SDK refreshes the installation ID via onRegistered.
@SuppressLint("MissingFirebaseInstanceTokenRefresh")
class WakeService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        if (Push.enabled(sillok) && message.data["wake"] == "2") Reconcile.enqueue(this, sync = true)
    }

    override fun onRegistered(installationId: String) {
        Push.changed(sillok)
    }
}
