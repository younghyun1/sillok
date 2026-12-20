package dev.cyh.sillok

import android.content.Context
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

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

    private suspend fun token(app: Sillok): String = suspendCancellableCoroutine { continuation ->
        start(app).token.addOnCompleteListener { response ->
            if (continuation.isActive) {
                if (response.isSuccessful) continuation.resume(response.result)
                else continuation.resumeWithException(IllegalStateException("No push token"))
            }
        }
    }

    suspend fun registerIfEnabled(app: Sillok) {
        if (enabled(app)) app.core.push(false, token(app))
    }

    suspend fun change(app: Sillok, enabled: Boolean) {
        if (!available) return
        val service = start(app)
        app.core.push(false, if (enabled) token(app) else null)
        prefs(app).edit().putBoolean("enabled", enabled).apply()
        service.isAutoInitEnabled = enabled
        if (!enabled) service.deleteToken()
    }
}

class WakeService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        if (Push.enabled(sillok)) Reconcile.enqueue(this, sync = true)
    }

    override fun onNewToken(token: String) {
        if (Push.enabled(sillok)) Reconcile.enqueue(this, sync = true, refreshToken = true)
    }
}
