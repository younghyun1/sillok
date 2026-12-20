package dev.cyh.sillok

import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*

@Composable
fun TaskList(screen: Screen, page: Agenda) {
    val state = rememberLazyListState()
    var expanded by remember(screen.query) { mutableStateOf(false) }
    val finished = remember(page.timeline) { page.timeline.asReversed().filter { it.finished != null } }
    LaunchedEffect(screen.query) { state.scrollToItem(0) }
    LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(bottom = 88.dp),
        verticalArrangement = Arrangement.spacedBy(if (page.compact) 2.dp else 6.dp)) {
        page.travel?.let { proposal ->
            item(key = "zone") {
                Panel {
                    Heading(proposal.title)
                    val stamp = java.time.Instant.ofEpochMilli(proposal.nextMs).atZone(java.time.ZoneId.systemDefault())
                    Caption("Move from ${proposal.previous} to ${proposal.zone}? Next local time · ${stamp.toLocalDate()} ${formatTime(proposal.nextMs)}")
                    Row {
                        TextButton(onClick = { screen.execute { screen.core.relocate(proposal.token, false) } }) { Text("Keep zone") }
                        Button(onClick = { screen.execute { screen.core.relocate(proposal.token, true) } }) { Text("Move future times") }
                    }
                }
            }
        }
        if (page.rows.isEmpty()) item {
            Panel {
                Heading(if (screen.query.search.isEmpty()) "Nothing here yet" else "No matches")
                Caption("Choose another day or archive, or add a task.")
            }
        }
        items(page.rows, key = { it.identity.archive + it.identity.item }) { row ->
            row.section?.let { Text(it, Modifier.padding(top = 12.dp, bottom = 6.dp), style = MaterialTheme.typography.titleSmall) }
            TaskLine(screen, row, page.compact, Modifier.animateItem(fadeInSpec = tween(130), fadeOutSpec = tween(90)))
        }
        if (finished.isNotEmpty()) {
            item(key = "completed") {
                val date = java.time.LocalDate.now().toString()
                val name = if (screen.query.date == date) "done today" else "done on this day"
                val count = if (page.condensed) "${finished.size}+" else finished.size.toString()
                TextButton(onClick = { expanded = !expanded }) {
                    Text((if (expanded) "Hide" else "Show") + " $count $name")
                }
            }
            if (expanded) items(finished) { tick ->
                tick.finished?.let { version ->
                    TextButton(
                        onClick = { screen.activity = ItemRef(tick.archive, tick.item, version) },
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)
                    ) {
                        Text(formatTime(tick.whenMs) + "   " + tick.label, Modifier.weight(1f))
                    }
                }
            }
        }
        item {
            if (page.condensed) Caption("Showing a limited timeline. Narrow the archive or filter.")
            Row {
                if (screen.query.cursor != null) TextButton(
                    onClick = { screen.navigate(screen.query.copy(cursor = null)) }) { Text("First page") }
                page.cursor?.let { cursor ->
                    TextButton(onClick = { screen.navigate(screen.query.copy(cursor = cursor)) }) { Text("Next page") }
                }
            }
        }
    }
}

@Composable
private fun TaskLine(screen: Screen, row: TaskRow, compact: Boolean, modifier: Modifier) {
    var menu by remember { mutableStateOf(false) }
    var confirm by remember { mutableStateOf(false) }
    val slot = row.slot
    val recorded = if (row.scheduled) slot == null && row.done > 0uL else row.completed
    val action = when {
        row.scheduled && recorded -> "Checked in"
        row.scheduled -> "Check in"
        recorded -> "Reopen"
        else -> "Complete"
    }
    val selected = screen.selected
    val accent = row.accent?.let { Color(0xff000000L or it.toLong()) } ?: MaterialTheme.colorScheme.secondary
    val color = if (row.identity in selected) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface
    val archive = screen.library?.archives?.find { it.archive == row.identity.archive }
    Surface(modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp), color = color) {
        Row(Modifier.clickable {
            when {
                selected.isNotEmpty() -> screen.pick(row.identity)
                row.editable && !row.trashed -> screen.open(row.identity)
                else -> screen.activity = row.identity
            }
        }.padding(horizontal = 6.dp, vertical = if (compact) 1.dp else 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.width(4.dp).height(38.dp).background(accent, RoundedCornerShape(4.dp)))
            if (selected.isNotEmpty()) Checkbox(row.identity in selected, { screen.pick(row.identity) })
            else if (!row.trashed) Checkbox(
                checked = recorded,
                onCheckedChange = { screen.toggle(row) },
                enabled = if (row.scheduled) slot?.available == true else row.editable,
                modifier = Modifier.semantics { contentDescription = "$action ${row.title}" }
            )
            Column(Modifier.weight(1f).padding(vertical = 7.dp)) {
                Text(listOf(row.icon, row.title).filter { it.isNotBlank() }.joinToString(" "),
                    style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium)
                val detail = listOfNotNull(
                    archive?.name,
                    slot?.let { if (it.status == "Snoozed") "Snoozed to ${formatTime(it.whenMs)}" else formatTime(it.whenMs) },
                    row.due?.let { "Due $it" },
                    if (row.scheduled) "${row.done} done" else row.status,
                    if (row.muted) "Muted" else null
                )
                Caption(detail.joinToString(" · "))
            }
            Box {
                IconButton(onClick = { menu = true },
                    modifier = Modifier.semantics { contentDescription = "Actions for ${row.title}" }) { Text("•••") }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    @Composable fun action(label: String, run: () -> Unit) {
                        DropdownMenuItem(text = { Text(label) }, onClick = { menu = false; run() })
                    }
                    if (slot?.available == true && !row.trashed) {
                        action("Done") { screen.check(slot, CheckIn.DONE, row.amount) }
                        action("Snooze…") { screen.chooseSnooze(slot) }
                        action("Skip once") { screen.check(slot, CheckIn.SKIP, row.amount) }
                    }
                    if (row.alert && !row.trashed) action(if (row.muted) "Unmute on device" else "Mute on device") {
                        screen.execute { screen.core.mute(row.identity, !row.muted) }
                    }
                    if (row.editable && !row.trashed) {
                        action("Edit") { screen.open(row.identity) }
                        action("Select") { screen.pick(row.identity) }
                    }
                    if (row.objective) action("Show children") {
                        screen.navigate(screen.query.copy(section = PaneKind.ALL, archive = row.identity.archive,
                            parent = row.identity.item, cursor = null))
                    }
                    action("View trend") {
                        screen.navigate(screen.query.copy(section = PaneKind.INSIGHTS, archive = row.identity.archive,
                            only = row.identity.item, view = "", viewArchive = "", category = "", parent = "", search = "", cursor = null))
                    }
                    action("Activity") { screen.activity = row.identity }
                    if (row.editable) action(if (row.trashed) "Restore" else "Move to trash") { confirm = true }
                }
            }
        }
    }
    if (confirm) {
        var alarms by remember { mutableStateOf(false) }
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Heading(if (row.trashed) "Restore item?" else "Move to trash?") },
            text = { Column {
                Text(row.title)
                if (row.trashed && row.scheduled) SwitchRow("Resume reminders", alarms) { alarms = it }
            } },
            confirmButton = {
                Button(onClick = {
                    confirm = false
                    screen.execute { screen.core.trash(row.identity, row.trashed, alarms, "No longer needed") }
                }) { Text(if (row.trashed) "Restore" else "Move to trash") }
            },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text("Cancel") } }
        )
    }
}

/** A journal row identifies a change. Several rows can open the same item's audit history. */
@Composable
fun DayHistory(screen: Screen, library: LibraryState, page: Agenda) {
    val names = remember(library.archives) { library.archives.associate { it.archive to it.name } }
    val state = rememberLazyListState()
    LaunchedEffect(screen.query) { state.scrollToItem(0) }
    LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(bottom = 56.dp)) {
        if (page.timeline.isEmpty()) item {
            Panel {
                Heading("No activity on this day")
                Caption("Choose another date or switch to All items.")
            }
        }
        items(page.timeline, key = { it.archive + it.activity?.operation }) { tick ->
            tick.activity?.let { event ->
                val by = if (event.author == library.account) "You" else "Member"
                val archive = names[tick.archive] ?: "Unavailable"
                val conflict = if (event.conflict) " · Conflicting edit" else ""
                Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable {
                    screen.activity = ItemRef(tick.archive, tick.item, event.version)
                }.padding(vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(formatTime(tick.whenMs), color = MaterialTheme.colorScheme.primary,
                        style = MaterialTheme.typography.labelLarge)
                    Column(Modifier.weight(1f)) {
                        Text(tick.label)
                        Caption("$archive · $by$conflict")
                    }
                }
                HorizontalDivider()
            }
        }
        item {
            if (page.timeline.isNotEmpty()) Caption("Showing current titles. Tap an item to review its changes.")
            Row {
                if (screen.query.cursor != null) TextButton(
                    onClick = { screen.navigate(screen.query.copy(cursor = null)) }) { Text("Most recent") }
                page.cursor?.let { cursor ->
                    TextButton(onClick = { screen.navigate(screen.query.copy(cursor = cursor)) }) { Text("Earlier") }
                }
            }
        }
    }
}
