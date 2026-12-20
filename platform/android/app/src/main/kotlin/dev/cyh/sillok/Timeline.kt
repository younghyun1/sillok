package dev.cyh.sillok

import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import java.time.LocalDate

@Composable
fun Timeline(screen: Screen, page: Agenda) {
    val query = screen.query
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
        if (page.timeline.isEmpty()) item { Caption("No times on this day.") }
        items(page.timeline) { moment ->
            val slot = moment.slot
            val amount = page.rows.find {
                it.identity.archive == moment.archive && it.identity.item == moment.item
            }?.amount ?: 1u
            Panel {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(formatTime(moment.whenMs), color = MaterialTheme.colorScheme.primary)
                    Text(moment.label, Modifier.weight(1f))
                }
                if (slot != null) {
                    Caption(slot.status)
                    Row {
                        if (slot.available) {
                            TextButton(onClick = { screen.check(slot, CheckIn.DONE, amount) }) { Text("Done") }
                            TextButton(onClick = { screen.check(slot, CheckIn.SNOOZE, amount) }) { Text("Snooze") }
                            TextButton(onClick = { screen.check(slot, CheckIn.SKIP, amount) }) { Text("Skip") }
                        }
                        if (slot.recorded) TextButton(onClick = {
                            screen.check(slot, CheckIn.UNDO, amount)
                        }) { Text("Undo") }
                    }
                }
            }
        }
        if (page.condensed || page.cursor != null) item { Caption("Limited to this page. Narrow filters for more detail.") }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Revisions(screen: Screen, target: ItemRef) {
    var before by remember { mutableStateOf<Long?>(null) }
    var revisions by remember { mutableStateOf(emptyList<Revision>()) }
    LaunchedEffect(before, target) {
        revisions = try {
            screen.core.history(target, before)
        } catch (cancelled: kotlinx.coroutines.CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            screen.issue = describe(error)
            emptyList()
        }
    }
    ModalBottomSheet(onDismissRequest = { screen.activity = null }) {
        LazyColumn(Modifier.fillMaxHeight(0.8f).padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item { Heading("Activity") }
            items(revisions, key = { it.cursor }) { entry ->
                Column {
                    Caption(formatTime(entry.whenMs, "EEE d MMM yyyy · HH:mm") + " · " + entry.author.take(8))
                    Text(entry.label)
                    if (entry.conflict) Text("Conflicting change", color = MaterialTheme.colorScheme.error)
                }
            }
            if (revisions.size == 128) item {
                TextButton(onClick = { before = revisions.lastOrNull()?.cursor }) { Text("Older changes") }
            }
        }
    }
}
