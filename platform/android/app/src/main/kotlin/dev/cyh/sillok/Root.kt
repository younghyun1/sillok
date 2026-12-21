package dev.cyh.sillok

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import java.time.LocalDate
import java.time.format.DateTimeFormatter

private val panes = listOf(PaneKind.TODAY, PaneKind.ALL, PaneKind.JOURNAL, PaneKind.INSIGHTS)
private val titles = listOf("Today", "Lists", "History", "Insights")

@Composable
fun Root(screen: Screen, openBrowser: (String) -> Unit) {
    val library = screen.library
    val draft = screen.editor
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        when {
            library == null -> Gate(screen)
            draft != null -> EditorScreen(screen, library, draft)
            screen.settings -> Settings(screen, library, openBrowser)
            else -> Home(screen, library)
        }
        screen.delayChoice?.let { Snooze(screen, it) }
        screen.issue?.let { issue ->
            AlertDialog(onDismissRequest = { screen.issue = null },
                title = { Text("Sillok") }, text = { Text(issue) },
                confirmButton = { TextButton(onClick = { screen.issue = null }) { Text("Close") } })
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Home(screen: Screen, library: LibraryState) {
    val snacks = remember { SnackbarHostState() }
    val query = screen.query
    val journal = query.section == PaneKind.JOURNAL
    val current = if (query.section == PaneKind.HISTORY) 2 else panes.indexOf(query.section).let { if (it < 0) 1 else it }
    var review by remember { mutableStateOf(false) }
    var add by remember { mutableStateOf(false) }
    var search by remember { mutableStateOf(query.search.isNotEmpty()) }
    val notice = screen.notice
    LaunchedEffect(notice) {
        if (notice != null) {
            val result = snacks.showSnackbar(
                message = notice.text,
                actionLabel = notice.undo?.let { "Undo" },
                withDismissAction = notice.undo != null,
                duration = if (notice.undo == null) SnackbarDuration.Short else SnackbarDuration.Long
            )
            if (result == SnackbarResult.ActionPerformed) notice.undo?.invoke()
            if (screen.notice === notice) screen.notice = null
        }
    }
    BackHandler(screen.reportReturn != null || (current == 3 && query.only.isNotEmpty())) {
        screen.reportReturn?.let { screen.navigate(it) } ?: screen.allCheckIns()
    }
    BackHandler(screen.selected.isNotEmpty() || search) {
        if (screen.selected.isNotEmpty()) screen.selected = emptyList()
        else {
            search = false
            screen.navigate(query.copy(search = "", area = SearchScope.SUMMARY, cursor = null))
        }
    }
    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        snackbarHost = { SnackbarHost(snacks) },
        bottomBar = {
            if (screen.selected.isNotEmpty()) BatchBar(screen, library)
            else NavigationBar(containerColor = MaterialTheme.colorScheme.surface) {
                titles.forEachIndexed { index, title ->
                    NavigationBarItem(selected = index == current, onClick = {
                        search = false
                        screen.reportReturn = null
                        screen.navigate(query.copy(
                            section = panes[index],
                            archive = screen.reportArchive ?: query.archive,
                            date = if (index == 2 && current == 0) query.date else LocalDate.now().toString(),
                            parent = "", search = "", only = "", cursor = null
                        ))
                    }, icon = { Glyph(index) }, label = { Text(title) })
                }
            }
        },
        floatingActionButton = {
            if (current < 2 && screen.selected.isEmpty()) {
                ExtendedFloatingActionButton(onClick = { add = true },
                    containerColor = MaterialTheme.colorScheme.primary,
                    contentColor = MaterialTheme.colorScheme.onPrimary) { Text("＋  Add") }
            }
        }
    ) { padding ->
        BoxWithConstraints(Modifier.padding(padding).fillMaxSize().padding(horizontal = 16.dp)) {
            val wide = maxWidth >= 780.dp
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Image(painterResource(R.drawable.sillok), null, Modifier.size(38.dp))
                    Spacer(Modifier.width(10.dp))
                    Text(titles[current], Modifier.weight(1f),
                        style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
                    TextButton(onClick = {
                        search = !search
                        if (!search) screen.navigate(query.copy(search = "", area = SearchScope.SUMMARY, cursor = null))
                    }) { Text(if (search) "Clear" else "Find") }
                    TextButton(onClick = { screen.settings = true }) { Text("Settings") }
                }
                if (search) {
                    Field("Find titles, tags or categories", query.search) {
                        screen.navigate(query.copy(search = it, cursor = null), debounce = true)
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        for ((scope, name) in listOf(SearchScope.SUMMARY to "Summary",
                            SearchScope.NOTES to "+ Notes", SearchScope.HISTORY to "+ History")) {
                            FilterChip(selected = query.area == scope, onClick = {
                                screen.navigate(query.copy(area = scope, cursor = null))
                            }, label = { Text(name) })
                        }
                    }
                }
                if (current != 1) DayBar(screen, timeline = current != 3 && !wide && !journal)
                screen.reportReturn?.let { origin ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        TextButton(onClick = { screen.navigate(origin) }) { Text("‹ Check-ins") }
                        TextButton(onClick = {
                            screen.reportReturn = null
                            screen.allCheckIns()
                        }) { Text("All tasks") }
                    }
                }
                if (current == 2) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(journal, { screen.navigate(query.copy(section = PaneKind.JOURNAL, cursor = null)) },
                        label = { Text("By day") })
                    FilterChip(!journal, { screen.navigate(query.copy(section = PaneKind.HISTORY, cursor = null)) },
                        label = { Text("All items") })
                }
                if (current == 1) ListTools(screen, library)
                val page = screen.page
                if (current == 3) Insights(screen)
                else if (page == null) LinearProgressIndicator(Modifier.fillMaxWidth())
                else {
                    val status = when {
                        page.conflicts > 0 -> "${page.conflicts} changes need review"
                        page.pending > 0 -> "${page.pending} changes saved locally"
                        screen.account?.online == true -> "Connected"
                        screen.account?.signedIn == true -> "Offline"
                        else -> "On this device"
                    }
                    val scope = library.archives.find { it.archive == query.archive }?.name ?: "All archives"
                    val view = library.views.find { it.key == query.view }?.name
                    if (page.conflicts > 0) {
                        TextButton(onClick = { review = true }) { Text(status) }
                    } else Caption(listOfNotNull(scope, view, status).joinToString("  ·  "))
                    Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        Box(Modifier.weight(1f)) {
                            if (journal) DayHistory(screen, library, page) else TaskList(screen, page)
                        }
                        if (wide && current != 1 && !journal) Box(Modifier.weight(0.8f)) { Timeline(screen, page) }
                    }
                }
            }
        }
    }
    if (review) ReviewSheet(screen, library.generation) { review = false }
    if (add) ModalBottomSheet(onDismissRequest = { add = false }) {
        var selected by remember { mutableStateOf(query.archive.ifEmpty { library.personal }) }
        Column(Modifier.padding(20.dp).navigationBarsPadding()) {
            DraftMenu(screen, library) { add = false }
            Heading("Add to")
            Menu(library.archives.find { it.archive == selected }?.name ?: "Archive",
                library.archives.map { it.name }) { selected = library.archives[it].archive }
            for ((kind, hint) in listOf("Task" to "One thing to do", "Chore" to "Set a time or repeat",
                "Objective" to "Group related tasks", "Log" to "Record finished work")) {
                TextButton(onClick = { add = false; screen.open(archive = selected, kind = kind) },
                    modifier = Modifier.fillMaxWidth()) {
                    Text(kind, Modifier.weight(1f))
                    Caption(hint)
                }
            }
        }
    }
    if (screen.timeline) ModalBottomSheet(onDismissRequest = { screen.timeline = false }) {
        Column(Modifier.fillMaxHeight(0.88f).padding(horizontal = 20.dp)) {
            DayBar(screen, timeline = false)
            screen.page?.let { Timeline(screen, it) }
        }
    }
    screen.activity?.let { Revisions(screen, it) }
}

@Composable
fun DayBar(screen: Screen, timeline: Boolean) {
    val query = screen.query
    val date = LocalDate.parse(query.date)
    fun shift(value: LocalDate) = screen.navigate(query.copy(date = value.toString(), cursor = null))
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        OutlinedButton(onClick = { shift(date.minusDays(1)) }, contentPadding = PaddingValues(0.dp),
            modifier = Modifier.size(48.dp).semantics { contentDescription = "Previous day" }, shape = RoundedCornerShape(15.dp)) { Text("‹") }
        TextButton(onClick = { shift(LocalDate.now()) }, modifier = Modifier.weight(1f)) {
            Text(date.format(DateTimeFormatter.ofPattern("EEE, d MMM")))
        }
        OutlinedButton(onClick = { shift(date.plusDays(1)) }, contentPadding = PaddingValues(0.dp),
            modifier = Modifier.size(48.dp).semantics { contentDescription = "Next day" }, shape = RoundedCornerShape(15.dp)) { Text("›") }
        if (timeline) TextButton(onClick = { screen.timeline = true }) { Text("Timeline") }
    }
}
