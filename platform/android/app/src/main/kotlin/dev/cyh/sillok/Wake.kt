package dev.cyh.sillok

import android.app.AlarmManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import dev.cyh.sillok.nativecore.AlarmAction
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import java.util.UUID

/** Receiver work is local only. A slow network must not delay confirmation or retain a wake lock. */
class AlarmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val raw = intent.data?.lastPathSegment ?: return
        val handle = try {
            UUID.fromString(raw).toString()
        } catch (_: IllegalArgumentException) {
            return
        }
        val command = intent.action ?: return
        val app = context.sillok
        val receipt = goAsync()
        app.scope.launch {
            try {
                withTimeoutOrNull(7_000) {
                    if (!app.resumeVault()) return@withTimeoutOrNull
                    when (command) {
                        "ring", "loud" -> app.alarms.ring(handle, command == "loud", intent.getBooleanExtra("sensitive", true))
                        else -> {
                            val action = when (command) {
                                "done" -> AlarmAction.DONE
                                "snooze" -> AlarmAction.SNOOZE
                                "skip" -> AlarmAction.SKIP
                                "dismiss" -> AlarmAction.DISMISS
                                else -> return@withTimeoutOrNull
                            }
                            app.core.respond(handle, action)
                            app.alarms.dismiss(handle)
                        }
                    }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                // Stale or already applied handles are intentionally not reissued.
            } finally {
                try {
                    Reconcile.enqueue(app, sync = command != "ring" && command != "loud" && command != "dismiss")
                } finally {
                    receipt.finish()
                }
            }
        }
    }
}

class ReconcileReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED ->
                Reconcile.enqueue(context, force = true, sync = true)
            Intent.ACTION_TIME_CHANGED, Intent.ACTION_TIMEZONE_CHANGED,
            AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED ->
                Reconcile.enqueue(context, force = true)
        }
    }
}

/** No periodic work. Refill and sync requests have separate coalescing keys. */
class Reconcile(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val app = applicationContext.sillok
        try {
            if (!app.resumeVault()) return Result.success()
            if (inputData.getBoolean("force", false)) app.alarms.reconcile(true)
            if (inputData.getBoolean("sync", false)) {
                val account = app.core.account()
                if (account.signedIn) {
                    withTimeoutOrNull(20_000) { app.core.synchronize(background = true) }
                    if (inputData.getBoolean("refreshToken", false)) Push.registerIfEnabled(app)
                }
            }
            app.alarms.reconcile()
            return Result.success()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            // Offline writes stay durable even if the system stops granting background time.
            return if (runAttemptCount < 2 && app.open) Result.retry() else Result.failure()
        }
    }

    companion object {
        fun enqueue(context: Context, force: Boolean = false, sync: Boolean = false, refreshToken: Boolean = false) {
            val request = OneTimeWorkRequestBuilder<Reconcile>().setInputData(
                workDataOf("force" to force, "sync" to sync, "refreshToken" to refreshToken)
            ).build()
            WorkManager.getInstance(context).enqueueUniqueWork(
                "sillok-$force-$sync-$refreshToken", ExistingWorkPolicy.REPLACE, request
            )
        }
    }
}
