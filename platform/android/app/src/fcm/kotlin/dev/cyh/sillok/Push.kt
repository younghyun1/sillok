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

    // Calling register() from onRegistered's worker would trigger another callback.
    suspend fun registerIfEnabled(app: Sillok) = registration.withLock {
        if (enabled(app)) app.core.push(false, FirebaseInstallations.getInstance().id.await())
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
            prefs(app).edit { putBoolean("enabled", false) }
            service.unregister().await()
        }
    }
}

// Lint still checks for onNewToken. The current SDK refreshes the installation ID via onRegistered.
@SuppressLint("MissingFirebaseInstanceTokenRefresh")
class WakeService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        if (Push.enabled(sillok)) Reconcile.enqueue(this, sync = true)
    }

    override fun onRegistered(installationId: String) {
        if (Push.enabled(sillok)) Reconcile.enqueue(this, sync = true, refreshToken = true)
    }
}
