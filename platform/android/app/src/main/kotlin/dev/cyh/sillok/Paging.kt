package dev.cyh.sillok

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

/** Page positions are ephemeral. Never put item IDs or search terms into a saved activity bundle. */
data class PagePath<T>(val number: Int = 1, val prior: List<T?> = emptyList()) {
    fun advance(cursor: T?) = PagePath(number + 1, prior.takeLast(1023) + listOf(cursor))
    fun back() = if (prior.isEmpty()) PagePath<T>() else PagePath(number - 1, prior.dropLast(1))
}

@Composable
fun PageControls(number: Int, previous: Boolean, next: Boolean, select: (Int) -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
        TextButton(onClick = { select(-1) }, enabled = previous) { Text("Previous") }
        if (number > 2) TextButton(onClick = { select(0) }) { Text("First") }
        Text("Page $number", style = MaterialTheme.typography.labelLarge)
        TextButton(onClick = { select(1) }, enabled = next) { Text("Next") }
    }
}

@Composable
fun ListPager(screen: Screen, page: Agenda) {
    val path = screen.pages
    if (screen.selected.isNotEmpty()) return
    if (screen.query.section == PaneKind.TODAY && page.cursor == null && path.number == 1 && page.rows.size < 16) return
    PageControls(path.number, path.prior.isNotEmpty(), page.cursor != null) { direction ->
        if (screen.page !== page) return@PageControls
        val cursor = when (direction) {
            1 -> page.cursor
            -1 -> path.prior.lastOrNull()
            else -> null
        }
        screen.pages = when (direction) {
            1 -> path.advance(screen.query.cursor)
            -1 -> path.back()
            else -> PagePath()
        }
        screen.navigate(screen.query.copy(cursor = cursor), turning = true)
    }
    PageSize(screen.pageSize) { size ->
        if (size == screen.pageSize) return@PageSize
        screen.pageSize = size
        screen.navigate(screen.query.copy(cursor = null))
    }
}

private val sizes = listOf(16, 32, 48, 64, 128)

@Composable
fun PageSize(current: Int, change: (Int) -> Unit) {
    Menu("$current per page", sizes.map { "$it per page" }) { index -> change(sizes[index]) }
}

@Composable
fun ParentChoice(screen: Screen, archive: String, excluding: String, parent: String,
                 exactTask: Boolean = false, select: (String) -> Unit) {
    var active by remember(archive, excluding) { mutableStateOf(false) }
    var search by remember(archive) { mutableStateOf("") }
    var completed by remember(archive) { mutableStateOf(false) }
    var path by remember(archive, excluding, search, completed) { mutableStateOf(PagePath<ParentCursor>()) }
    var cursor by remember(archive, excluding, search, completed) { mutableStateOf<ParentCursor?>(null) }
    var chosen by remember(archive, parent) { mutableStateOf<String?>(null) }
    var options by remember(archive, search, completed, cursor, active) { mutableStateOf<ParentOptions?>(null) }
    var failed by remember(archive, search, completed, cursor, active) { mutableStateOf(false) }
    BackHandler(active) { active = false }
    LaunchedEffect(active, search, archive, excluding, parent, completed, exactTask, cursor) {
        if (!active && parent.isBlank()) return@LaunchedEffect
        if (search.isNotEmpty() && cursor == null) delay(150)
        try {
            val result = screen.core.findParents(ParentFilter(archive, excluding, parent, search, completed, exactTask, cursor))
            chosen = result.selected?.title
            options = result
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            failed = true
            screen.issue = describe(error)
        }
    }
    TextButton(onClick = { active = !active }) {
        val label = if (parent.isBlank()) "Choose parent" else "Parent · " + (chosen ?: parent.take(8))
        Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
    if (active) {
        Field("Find objective", search) { if (it.length <= 128) search = it }
        SwitchRow("Include completed", completed) { completed = it }
        TextButton(onClick = { select(""); active = false }) { Text("No parent") }
        val result = options
        if (result == null) {
            Caption(if (failed) "Unable to load parents." else "Searching…")
        } else {
            if (result.rows.isEmpty()) Caption("No matching objectives in this archive.")
            result.rows.forEach { row ->
                TextButton(onClick = { select(row.item); active = false }, modifier = Modifier.fillMaxWidth()) {
                    Text(row.title, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (row.completed) Caption("Done")
                    if (parent == row.item) Caption("Selected")
                }
            }
            if (path.number > 1 || result.next != null) {
                PageControls(path.number, path.prior.isNotEmpty(), result.next != null) { direction ->
                    when (direction) {
                        1 -> { path = path.advance(cursor); cursor = result.next }
                        -1 -> { cursor = path.prior.lastOrNull(); path = path.back() }
                        else -> { cursor = null; path = PagePath() }
                    }
                }
            }
        }
    }
}
