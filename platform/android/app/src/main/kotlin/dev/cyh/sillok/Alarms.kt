package dev.cyh.sillok

import android.Manifest
import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.net.Uri
import androidx.core.content.edit
import androidx.core.app.NotificationCompat
import dev.cyh.sillok.nativecore.Alarm
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** OS requests are named by random delivery handles. No task text, timestamps or tokens in preferences. */
class Alarms(private val app: Sillok) {
    private val clock = app.getSystemService(AlarmManager::class.java)
    private val center = app.getSystemService(NotificationManager::class.java)
    private val preferences = app.getSharedPreferences("alarm_handles", Context.MODE_PRIVATE)
    private val guard = Mutex()
    private val normal = "reminders"
    private val strong = "strong"
    private var lastSound: Long? = null
    val exact get() = clock.canScheduleExactAlarms()
    val allowed get() = center.areNotificationsEnabled() &&
        app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun channels() {
        val reminder = NotificationChannel(normal, "Reminders", NotificationManager.IMPORTANCE_DEFAULT)
        reminder.setSound(
            RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION),
            AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION_EVENT).build()
        )
        val alarm = NotificationChannel(strong, "Strong alerts", NotificationManager.IMPORTANCE_HIGH)
        alarm.setSound(
            RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM),
            AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).build()
        )
        center.createNotificationChannels(listOf(reminder, alarm))
    }

    private fun intent(handle: String, action: String, exists: Boolean = false): PendingIntent? {
        val flags = if (exists) PendingIntent.FLAG_NO_CREATE else PendingIntent.FLAG_UPDATE_CURRENT
        val event = Intent(app, AlarmReceiver::class.java).apply {
            data = Uri.Builder().scheme("sillok-local").authority("alarm").appendPath(handle).build()
            this.action = action
        }
        return PendingIntent.getBroadcast(app, 0, event, flags or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun withdraw(handle: String) {
        for (kind in listOf("ring", "loud")) {
            intent(handle, kind, true)?.let { pending ->
                clock.cancel(pending)
                pending.cancel()
            }
        }
        center.cancel(handle, 1)
    }

    suspend fun clear() = guard.withLock {
        clock.cancelAll()
        for (handle in preferences.getStringSet("pending", null).orEmpty()) withdraw(handle)
        center.cancelAll()
        preferences.edit { clear() }
    }

    private fun arm(entry: Alarm) {
        val handle = entry.handle
        val operation = intent(handle, if (entry.strong) "loud" else "ring") ?: return
        if (entry.strong && exact) {
            try {
                clock.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, entry.fireMs, operation)
                return
            } catch (_: SecurityException) {
                // Permission changed between the check and the call.
            }
        }
        clock.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, entry.fireMs, operation)
    }

    /** A confirmed queue can be rebuilt after a cold start without reading the network. */
    suspend fun reconcile(force: Boolean = false): Coverage = guard.withLock {
        if (!app.open) return@withLock Coverage()
        channels()
        val allowedNow = allowed
        val prior = preferences.getStringSet("pending", null).orEmpty()
        val accepted = mutableSetOf<String>()
        var last: Long? = null
        var incomplete = false
        val horizon = app.core.horizon(if (allowedNow) 48u else 0u)
        for (handle in horizon.cancel) withdraw(handle)
        for (entry in horizon.alerts) {
            val channel = if (entry.strong) strong else normal
            if (center.getNotificationChannel(channel)?.importance == NotificationManager.IMPORTANCE_NONE) {
                withdraw(entry.handle)
                incomplete = true
                continue
            }
            // Force re-registration on boot, clock or permission changes. Other wakes update a diff.
            if (force || entry.handle !in prior) arm(entry)
            accepted += entry.handle
            last = entry.fireMs
        }
        preferences.edit { putStringSet("pending", accepted) }
        app.core.acknowledge(accepted.toList(), horizon.cancel)
        if (horizon.cancel.size == 64) Reconcile.enqueue(app)
        Coverage(last, horizon.limited, allowedNow, exact, incomplete)
    }

    suspend fun ring(handle: String) = guard.withLock {
        if (!app.open || !allowed) return@withLock
        val entry = app.core.presentation(handle) ?: return@withLock
        val loud = entry.strong
        val sensitive = entry.sensitive
        channels()
        val activity = PendingIntent.getActivity(
            app, 0, Intent(app, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        // Doze can deliver several broadcasts at once. Keep the actions on each child, but
        // permit a single sound while draining this burst. The OS groups the visible children.
        val now = android.os.SystemClock.elapsedRealtime()
        val quiet = lastSound?.let { now - it in 0L..15_000L } == true
        val alert = NotificationCompat.Builder(app, if (loud) strong else normal)
            .setSmallIcon(R.drawable.check)
            .setSilent(quiet)
            .setContentTitle("Sillok")
            .setContentText(entry.title ?: "A reminder is due")
            .setVisibility(NotificationCompat.VISIBILITY_SECRET)
            .setCategory(if (loud) NotificationCompat.CATEGORY_ALARM else NotificationCompat.CATEGORY_REMINDER)
            .setContentIntent(activity)
            .setDeleteIntent(intent(handle, "dismiss"))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
        for ((name, action) in listOf("Done" to "done", "Snooze 10 min" to "snooze", "Skip" to "skip")) {
            alert.addAction(NotificationCompat.Action.Builder(0, name, intent(handle, action))
                .setAuthenticationRequired(sensitive).build())
        }
        try {
            center.notify(handle, 1, alert.build())
            if (!quiet) lastSound = now
        } catch (_: SecurityException) {
            // Android can revoke permission at any point. Foreground settings report it.
        }
    }

    fun dismiss(handle: String) = center.cancel(handle, 1)
}

data class Coverage(
    val last: Long? = null, val limited: Boolean = false, val allowed: Boolean = false,
    val exact: Boolean = false, val incomplete: Boolean = false
)
