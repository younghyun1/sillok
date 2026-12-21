package dev.cyh.sillok

import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId

@Composable
fun Timeline(screen: Screen, page: Agenda) {
    val query = screen.query
    val preview = query.section == PaneKind.UPCOMING
    var activity by remember(query.section) { mutableStateOf(query.section == PaneKind.HISTORY) }
    val ticks = remember(page.timeline, activity) { page.timeline.filter { (it.slot == null) == activity } }
    LazyColumn(Modifier.fillMaxSize().pointerInput(query) {
        var distance = 0f
        detectHorizontalDragGestures(
            onDragStart = { distance = 0f },
            onDragEnd = {
                val threshold = 64.dp.toPx()
                val move = when {
                    distance > threshold -> -1L
                    distance < -threshold -> 1L
                    else -> 0L
                }
                if (move != 0L) screen.navigate(query.copy(
                    date = LocalDate.parse(query.date).plusDays(move).toString(), cursor = null
                ))
            },
            onHorizontalDrag = { _, delta -> distance += delta }
        )
    }, verticalArrangement = Arrangement.spacedBy(8.dp), contentPadding = PaddingValues(bottom = 48.dp)) {
        item { Heading("Timeline") }
        if (!preview) item {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(!activity, { activity = false }, label = { Text("Planned") })
                FilterChip(activity, { activity = true }, label = { Text("Activity") })
            }
        }
        if (ticks.isEmpty()) item {
            Caption(if (activity) "No changes on this day." else "No scheduled times.")
        }
        items(ticks) { moment -> MomentRow(screen, moment, preview) }
        if (page.condensed || page.cursor != null) item { Caption("Limited to this page. Narrow filters for more detail.") }
    }
}

private fun slotCaption(moment: Moment, slot: Occurrence): String {
    val delayed = slot.whenMs != moment.whenMs
    val at = if (delayed) slot.whenMs else moment.actualMs ?: return slot.status
    val zone = ZoneId.systemDefault()
    val sameDay = Instant.ofEpochMilli(at).atZone(zone).toLocalDate() ==
        Instant.ofEpochMilli(moment.whenMs).atZone(zone).toLocalDate()
    val time = formatTime(at, if (sameDay) "HH:mm" else "d MMM · HH:mm")
    return if (delayed) "Snoozed until $time" else "${slot.status} at $time"
}

@Composable
private fun MomentRow(screen: Screen, moment: Moment, preview: Boolean) {
    val time = formatTime(moment.whenMs, if (preview) "EEE d MMM · HH:mm" else "HH:mm")
    val title = "${moment.label} · $time"
    Panel {
        TextButton(onClick = {
            screen.timeline = false
            screen.activity = ItemRef(moment.archive, moment.item, moment.finished ?: "")
        }, contentPadding = PaddingValues(0.dp), modifier = Modifier.fillMaxWidth().semantics {
            contentDescription = "History for $title"
        }) {
            Text(time, color = MaterialTheme.colorScheme.primary)
            Spacer(Modifier.width(12.dp))
            Text(moment.label, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurface)
        }
        moment.slot?.let { slot ->
            Caption(slotCaption(moment, slot))
            if (slot.available || moment.canUndo) FlowRow {
                if (slot.available) {
                    MomentAction("Done", title) { screen.check(slot, CheckIn.DONE, slot.amount) }
                    MomentAction("Snooze", title) { screen.chooseSnooze(slot) }
                    MomentAction("Skip", title) { screen.check(slot, CheckIn.SKIP, slot.amount) }
                }
                if (moment.canUndo) MomentAction("Undo", title) { screen.check(slot, CheckIn.UNDO, slot.amount) }
            }
        }
    }
}

@Composable
private fun MomentAction(label: String, title: String, perform: () -> Unit) {
    TextButton(onClick = perform, modifier = Modifier.semantics {
        contentDescription = "$label · $title"
    }) { Text(label) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Revisions(screen: Screen, target: ItemRef) {
    var path by remember(target) { mutableStateOf(PagePath<Long>()) }
    var before by remember(target) { mutableStateOf<Long?>(null) }
    var size by remember(target) { mutableIntStateOf(16) }
    var state by remember(target, before, size) { mutableStateOf<RevisionPage?>(null) }
    var failure by remember(target, before, size) { mutableStateOf<String?>(null) }
    var attempt by remember(target) { mutableIntStateOf(0) }
    LaunchedEffect(before, target, size, attempt) {
        failure = null
        try {
            state = screen.core.historyPage(target, before, size.toUShort())
        } catch (cancelled: kotlinx.coroutines.CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            failure = describe(error)
        }
    }
    ModalBottomSheet(onDismissRequest = { screen.activity = null }) {
        LazyColumn(Modifier.fillMaxHeight(0.8f).padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item { Heading("Activity") }
            val page = state
            if (page == null) item {
                failure?.let { message ->
                    Text(message)
                    TextButton(onClick = { attempt++ }) { Text("Retry") }
                } ?: LinearProgressIndicator(Modifier.fillMaxWidth())
            }
            items(page?.rows.orEmpty(), key = { it.cursor }) { entry ->
                Column {
                    val actor = if (entry.author == screen.library?.account) "You" else entry.author
                    Caption(formatTime(entry.whenMs, "EEE d MMM yyyy · HH:mm") + " · " + actor)
                    Text(entry.label)
                    if (entry.conflict) Text("Conflicting change", color = MaterialTheme.colorScheme.error)
                }
            }
            if (page != null) item {
                PageControls(path.number, path.prior.isNotEmpty(), page.next != null) { direction ->
                    if (state !== page) return@PageControls
                    val next = when (direction) {
                        1 -> page.next
                        -1 -> path.prior.lastOrNull()
                        else -> null
                    }
                    path = when (direction) {
                        1 -> path.advance(before)
                        -1 -> path.back()
                        else -> PagePath()
                    }
                    before = next
                }
                PageSize(size) { value ->
                    if (value != size) {
                        size = value
                        path = PagePath()
                        before = null
                    }
                }
            }
        }
    }
}
