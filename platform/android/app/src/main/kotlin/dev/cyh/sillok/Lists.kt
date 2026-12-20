package dev.cyh.sillok

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*

@Composable
fun ListTools(screen: Screen, library: LibraryState) {
    val query = screen.query
    val books = library.archives
    val groups = library.categories.filter { query.archive.isEmpty() || query.archive == it.archive }
    val views = library.views
    val options = listOf(PaneKind.ALL, PaneKind.INBOX, PaneKind.UPCOMING, PaneKind.TRASH)
    val labels = listOf("Open", "Inbox", "Upcoming", "Trash")
    var organize by remember { mutableStateOf(false) }
    Column {
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            options.forEachIndexed { index, pane ->
                FilterChip(query.section == pane, { screen.navigate(query.copy(section = pane, cursor = null)) },
                    label = { Text(labels[index]) })
            }
            TextButton(onClick = { organize = true }) { Text("Organize") }
        }
        Row(Modifier.horizontalScroll(rememberScrollState())) {
            Menu(books.find { it.archive == query.archive }?.name ?: "All archives",
                listOf("All archives") + books.map { it.name }) {
                screen.navigate(query.copy(archive = books.getOrNull(it - 1)?.archive.orEmpty(), parent = "",
                    category = "", view = "", viewArchive = "", cursor = null))
            }
            Menu(groups.find { it.key == query.category }?.name ?: "Category",
                listOf("All categories") + groups.map { it.name }) {
                val group = groups.getOrNull(it - 1)
                screen.navigate(query.copy(category = group?.key.orEmpty(), archive = group?.archive ?: query.archive, cursor = null))
            }
            Menu(views.find { it.key == query.view }?.name ?: "Saved views",
                listOf("No saved view") + views.map { it.name }) {
                val target = views.getOrNull(it - 1)
                screen.navigate(query.copy(view = target?.key.orEmpty(), viewArchive = target?.archive.orEmpty(), cursor = null))
            }
            if (query.view.isNotEmpty()) {
                val active = query.view == screen.favorite
                TextButton(onClick = {
                    screen.execute { screen.favorite = screen.core.favorite(if (active) "" else query.view) }
                }) { Text(if (active) "Unpin view" else "Pin view") }
            }
            if (query.parent.isNotEmpty()) TextButton(onClick = {
                screen.navigate(query.copy(parent = "", cursor = null))
            }) { Text("All parents") }
        }
    }
    if (organize) Organization(screen, library) { organize = false }
}

@Composable
fun BatchBar(screen: Screen, library: LibraryState) {
    val groups = library.categories.filter { it.archive == screen.selected.firstOrNull()?.archive }
    var finish by remember { mutableStateOf(false) }
    Surface {
        Row(Modifier.horizontalScroll(rememberScrollState()).navigationBarsPadding().padding(8.dp)) {
            TextButton(onClick = { screen.selected = emptyList() }) { Text("Clear (${screen.selected.size})") }
            TextButton(onClick = { finish = true }) { Text("Complete") }
            Menu("Add category", groups.map { it.name }) { screen.batch(EditBatch.ATTACH, groups[it].key) }
            Menu("Remove category", groups.map { it.name }) { screen.batch(EditBatch.DETACH, groups[it].key) }
        }
    }
    if (finish) Confirm("Complete ${screen.selected.size} items?",
        "This closes entire tasks, including future reminders for selected chores.", "Complete",
        { finish = false }) { screen.batch(EditBatch.COMPLETE) }
}
