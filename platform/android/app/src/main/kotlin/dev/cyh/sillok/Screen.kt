package dev.cyh.sillok

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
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
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class Notice(val text: String, val undo: (() -> Unit)? = null)

fun describe(error: Exception): String = when (error) {
    is Fault.Invalid -> error.detail
    is Fault.Conflict -> "This item changed. Compare changes in the editor before saving."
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
    // Cancel the active vault's work as a group without detaching from the ViewModel.
    private fun sessionScope(): CoroutineScope {
        val parent = viewModelScope.coroutineContext
        return CoroutineScope(parent + SupervisorJob(parent[Job]))
    }

    private var session = sessionScope()
    private var observer: Job? = null
    private var loading: Job? = null
    private var wake: Job? = null
    private var pendingCallback: String? = null
    var enrolled by mutableStateOf<Boolean?>(null)
    var opening by mutableStateOf(false)
    var library by mutableStateOf<LibraryState?>(null)
    var account by mutableStateOf<AccountState?>(null)
    var page by mutableStateOf<Agenda?>(null)
    var stats by mutableStateOf<Stats?>(null)
    var reportReturn by mutableStateOf<Browse?>(null)
    var reportArchive: String? = null
    var coverage by mutableStateOf(Coverage())
    private var lastDate = LocalDate.now()
    var query by mutableStateOf(initial())
    var pages by mutableStateOf(PagePath<String>())
    var pageSize by mutableIntStateOf(48)
    var dayCount by mutableIntStateOf(35)
    var editor by mutableStateOf<Composer?>(null)
    var activity by mutableStateOf<ItemRef?>(null)
    var settings by mutableStateOf(false)
    var timeline by mutableStateOf(false)
    var favorite by mutableStateOf("")
    var selected by mutableStateOf(emptyList<ItemRef>())
    var delayChoice by mutableStateOf<SnoozeChoice?>(null)
    var notice by mutableStateOf<Notice?>(null)
    var issue by mutableStateOf<String?>(null)
    var pendingDraft: Job? = null
    var saving by mutableStateOf(false)

    private fun initial() = Browse(
        PaneKind.TODAY, LocalDate.now().toString(), ZoneId.systemDefault().id,
        "", SearchScope.SUMMARY, "", "", "", "", "", "", null
    )

    fun execute(action: suspend CoroutineScope.() -> Unit): Job = session.launch {
        try {
            action()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Fault.Locked) {
            if (isActive && library != null) lock()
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
            if (app.resumeVault()) begin() else if (library != null) reset()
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

    // Discard obsolete screen jobs and transient controls without dropping the background key.
    private fun restricted(current: LibraryState): Boolean {
        val prior = library ?: return false
        if (prior.account == current.account && prior.device == current.device &&
            prior.archives.all { book -> current.archives.any { it.archive == book.archive && it.role == book.role } }) {
            return false
        }
        reset()
        issue = "Archive access changed. Showing authorized lists."
        execute { begin() }
        return true
    }

    private suspend fun begin() {
        val first = library == null
        val catalog = core.library()
        if (restricted(catalog)) return
        library = catalog
        if (first) {
            favorite = core.favorite(null)
            catalog.views.find { it.key == favorite }?.let {
                query = query.copy(viewArchive = it.archive, view = it.key)
            }
        }
        val today = LocalDate.now()
        val follow = query.date == lastDate.toString() && query.section in setOf(PaneKind.TODAY, PaneKind.INSIGHTS)
        val zone = ZoneId.systemDefault().id
        val date = if (follow) today.toString() else query.date
        if (date != query.date || zone != query.zone) pages = PagePath()
        query = query.copy(zone = zone, date = date, cursor = if (date == query.date && zone == query.zone) query.cursor else null)
        lastDate = today
        load()
        reconcile(force = true)
        core.standby(!app.foreground)
        account = core.account()
        if (account?.signedIn == true) Push.resume(app)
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
                if (restricted(current)) return@execute
                seen = current.generation
                library = current
                account = core.account()
                if (query.archive.isNotEmpty() && current.archives.none { it.archive == query.archive }) {
                    pages = PagePath()
                    query = initial()
                    editor = null
                    delayChoice = null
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

    fun navigate(next: Browse, debounce: Boolean = false, turning: Boolean = false) {
        if (!turning) pages = PagePath()
        selected = emptyList()
        if (next.section != query.section || next.cursor != query.cursor || next.date != query.date ||
            next.only != query.only || next.archive != query.archive) page = null
        if (next.section == PaneKind.INSIGHTS && next != query) stats = null
        if (next.section != PaneKind.TODAY || next.only != reportReturn?.only) reportReturn = null
        if (next.section == PaneKind.INSIGHTS && next.only.isNotEmpty() && query.only.isEmpty()) {
            reportArchive = query.archive
        }
        query = if (next.section == PaneKind.INSIGHTS || reportReturn != null) next else next.copy(only = "")
        if (query.only.isEmpty()) reportArchive = null
        load(debounce)
    }

    fun showReportDay(date: String) {
        reportReturn = query
        navigate(query.copy(section = PaneKind.TODAY, date = date, cursor = null))
        timeline = true
    }

    fun allCheckIns() {
        navigate(query.copy(archive = reportArchive ?: query.archive, only = "", cursor = null))
    }

    fun load(debounce: Boolean = false) {
        loading?.cancel()
        val snapshot = query
        loading = execute {
            if (debounce) delay(180)
            val deadline = if (snapshot.section == PaneKind.INSIGHTS) {
                val start = LocalDate.parse(snapshot.date).minusDays(dayCount - 1L)
                val result = core.insights(snapshot.copy(date = start.toString()), dayCount.toUShort())
                if (!isActive || query != snapshot) return@execute
                stats = result
                result.refreshMs
            } else {
                val result = core.agendaPage(snapshot, pageSize.toUShort())
                if (!isActive || query != snapshot) return@execute
                if (snapshot.cursor != null && result.cursor == null && result.rows.isEmpty() && result.timeline.isEmpty()) {
                    navigate(snapshot.copy(cursor = null))
                    return@execute
                }
                page = result
                result.refreshMs
            }
            if (!app.foreground) return@execute
            val midnight = LocalDate.now().plusDays(1).atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli()
            delay((minOf(deadline ?: midnight, midnight) - System.currentTimeMillis()).coerceAtLeast(1))
            if (!isActive || !app.foreground || query != snapshot) return@execute
            val day = LocalDate.now()
            val zone = ZoneId.systemDefault().id
            val follow = snapshot.section in setOf(PaneKind.TODAY, PaneKind.INSIGHTS) && snapshot.date == lastDate.toString()
            val date = if (follow) day.toString() else snapshot.date
            if (snapshot.zone != zone || snapshot.date != date) {
                pages = PagePath()
                query = snapshot.copy(date = date, zone = zone, cursor = null)
            }
            lastDate = day
            load()
        }
    }

    private fun reset() {
        session.cancel()
        session = sessionScope()
        library = null
        account = null
        page = null
        stats = null
        reportReturn = null
        reportArchive = null
        pages = PagePath()
        query = initial()
        editor = null
        delayChoice = null
        activity = null
        timeline = false
        settings = false
        selected = emptyList()
        issue = null
        notice = null
        favorite = ""
        pendingCallback = null
        pendingDraft?.cancel()
        pendingDraft = null
        saving = false
    }

    fun lock() {
        reset()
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
