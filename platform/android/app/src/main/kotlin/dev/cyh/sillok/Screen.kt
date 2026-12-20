package dev.cyh.sillok

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.cyh.sillok.nativecore.*
import java.time.LocalDate
import java.time.ZoneId
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class Notice(val text: String, val undo: (() -> Unit)? = null)

fun describe(error: Exception): String = when (error) {
    is Fault.Invalid -> error.detail
    is Fault.Conflict -> "This item changed. Reopen it before saving."
    is Fault.Offline -> "Offline. Changes stay on this device until sync resumes."
    is Fault.SignIn -> "Sign in to synchronize."
    is Fault.Access -> "Could not open the vault. Check your password or recovery key."
    is Fault.Denied -> "You do not have permission for this change."
    is Fault.Trust -> "Verification failed. Check the server or device code."
    is Fault.Locked -> "Unlock the vault first."
    else -> "Operation failed. Please try again."
}

class Screen(application: Application) : AndroidViewModel(application) {
    val app = application.sillok
    val core get() = app.core
    private var session = SupervisorJob(viewModelScope.coroutineContext[Job])
    private var observer: Job? = null
    private var loading: Job? = null
    private var wake: Job? = null
    private var pendingCallback: String? = null
    var enrolled by mutableStateOf<Boolean?>(null)
    var opening by mutableStateOf(false)
    var library by mutableStateOf<Library?>(null)
    var account by mutableStateOf<AccountState?>(null)
    var page by mutableStateOf<Agenda?>(null)
    var stats by mutableStateOf<Stats?>(null)
    var coverage by mutableStateOf(Coverage())
    private var lastDate = LocalDate.now()
    var query by mutableStateOf(initial())
    var dayCount by mutableStateOf(35)
    var editor by mutableStateOf<Composer?>(null)
    var activity by mutableStateOf<ItemRef?>(null)
    var settings by mutableStateOf(false)
    var timeline by mutableStateOf(false)
    var favorite by mutableStateOf("")
    var selected by mutableStateOf(emptyList<ItemRef>())
    var notice by mutableStateOf<Notice?>(null)
    var issue by mutableStateOf<String?>(null)
    var saving by mutableStateOf(false)

    private fun initial() = Browse(
        PaneKind.TODAY, LocalDate.now().toString(), ZoneId.systemDefault().id,
        "", "", "", "", "", "", null
    )

    fun execute(action: suspend CoroutineScope.() -> Unit): Job = viewModelScope.launch(session) {
        try {
            action()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            issue = describe(error)
        }
    }

    fun callback(url: String) {
        if (app.open) execute { core.callback(url) } else pendingCallback = url
    }

    fun enter() {
        app.foreground = true
        if (opening) return
        execute {
            enrolled = withContext(Dispatchers.IO) { core.enrolled() }
            if (app.resumeVault()) begin()
        }
    }

    fun leave() {
        app.foreground = false
        observer?.cancel()
        loading?.cancel()
        if (app.open) execute { core.standby(true) }
    }

    fun unlock(password: String, fresh: String?, old: String?, remember: Boolean) {
        if (opening) return
        opening = true
        execute {
            try {
                app.unlock(password, fresh, old, remember)
                enrolled = true
                if (remember && !app.trusted) issue = "Background access unavailable. Keep Sillok open for reminders."
                begin()
            } finally {
                opening = false
            }
        }
    }

    private suspend fun begin() {
        val first = library == null
        val catalog = core.library()
        library = catalog
        if (first) {
            favorite = core.favorite(null)
            catalog.views.find { it.key == favorite }?.let {
                query = query.copy(viewArchive = it.archive, view = it.key)
            }
        }
        val today = LocalDate.now()
        val follow = query.date == lastDate.toString() && query.section == PaneKind.TODAY
        query = query.copy(zone = ZoneId.systemDefault().id, date = if (follow) today.toString() else query.date)
        lastDate = today
        load()
        reconcile(force = true)
        core.standby(!app.foreground)
        account = core.account()
        pendingCallback?.let { url ->
            pendingCallback = null
            core.callback(url)
        }
        observer?.cancel()
        observer = execute {
            var seen = catalog.generation
            while (isActive && app.foreground) {
                core.changed(seen)
                val current = core.library()
                seen = current.generation
                library = current
                account = core.account()
                if (query.archive.isNotEmpty() && current.archives.none { it.archive == query.archive }) {
                    query = initial()
                    editor = null
                }
                load()
                reconcile()
            }
        }
    }

    fun reconcile(force: Boolean = false) {
        // Serialize system registration even if several local commits arrive together.
        wake?.cancel()
        wake = execute {
            coverage = withContext(Dispatchers.IO) { app.alarms.reconcile(force) }
        }
    }

    fun navigate(next: Browse, debounce: Boolean = false) {
        selected = emptyList()
        query = next
        load(debounce)
    }

    fun load(debounce: Boolean = false) {
        loading?.cancel()
        val snapshot = query
        loading = execute {
            if (debounce) delay(180)
            if (snapshot.section == PaneKind.INSIGHTS) {
                val start = LocalDate.parse(snapshot.date).minusDays(dayCount - 1L)
                stats = core.insights(snapshot.copy(date = start.toString()), dayCount.toUShort())
            } else {
                page = core.agenda(snapshot)
            }
        }
    }

    fun lock() {
        session.cancel()
        session = SupervisorJob(viewModelScope.coroutineContext[Job])
        library = null
        account = null
        page = null
        stats = null
        query = initial()
        editor = null
        activity = null
        timeline = false
        settings = false
        selected = emptyList()
        issue = null
        notice = null
        favorite = ""
        pendingCallback = null
        saving = false
        opening = true
        execute {
            try {
                app.lock()
            } finally {
                opening = false
            }
        }
    }
}
