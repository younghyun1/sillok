package dev.cyh.sillok

import android.app.Application
import android.content.Context
import dev.cyh.sillok.nativecore.Mobile
import dev.cyh.sillok.nativecore.Fault
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Activity and receivers share exactly one process-local storage owner. */
class Sillok : Application() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    // Android can expose /data/user/0 through an app-specific symlink. Resolve
    // the OS-provided root once, keeping SQLite's no-follow check on every file.
    val core by lazy { Mobile(noBackupFilesDir.canonicalPath) }
    val alarms by lazy { Alarms(this) }
    private val device by lazy { DeviceKey(this) }
    private val entry = Mutex()
    @Volatile var open = false
        private set
    @Volatile var foreground = false
    @Volatile var trusted = false
        private set

    override fun onCreate() {
        super.onCreate()
        Push.initialize(this)
    }

    suspend fun resumeVault(): Boolean = withContext(Dispatchers.IO) {
        entry.withLock {
            if (open) {
                if (core.sessionRemainingMs() > 0) return@withLock true
                open = false
                trusted = false
                device.erase()
                alarms.clear()
                return@withLock false
            }
            val key = device.read() ?: return@withLock false
            try {
                core.restore(key, !foreground)
                trusted = true
                open = true
                true
            } catch (_: Fault.Locked) {
                device.erase()
                alarms.clear()
                false
            } finally {
                key.fill(0)
            }
        }
    }

    suspend fun unlock(password: String, kit: String?, old: String?, remember: Boolean) =
        withContext(Dispatchers.IO) {
            entry.withLock {
                val key = core.unlock(password, kit, old, remember)
                open = true
                trusted = false
                if (key == null) {
                    device.erase()
                } else {
                    try {
                        device.save(key)
                        trusted = true
                    } catch (cancelled: CancellationException) {
                        throw cancelled
                    } catch (_: Exception) {
                        // The vault is still available with a password. Surface missing background access.
                        device.erase()
                    } finally {
                        key.fill(0)
                    }
                }
            }
        }

    suspend fun lock() = withContext(Dispatchers.IO) {
        entry.withLock {
            open = false
            trusted = false
            try {
                device.erase()
            } finally {
                try {
                    core.seal()
                } finally {
                    alarms.clear()
                }
            }
        }
    }
}

val Context.sillok: Sillok get() = applicationContext as Sillok
