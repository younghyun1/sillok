package dev.cyh.sillok

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import kotlinx.coroutines.CancellationException

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ReviewSheet(screen: Screen, generation: Long, dismiss: () -> Unit) {
    val archive = screen.query.archive
    var before by remember(archive) { mutableStateOf<Long?>(null) }
    var changes by remember(archive) { mutableStateOf<List<CompetingEdit>?>(null) }
    LaunchedEffect(archive, generation, before) {
        try {
            changes = screen.core.conflicts(archive, before)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            screen.issue = describe(error)
            dismiss()
        }
    }
    ModalBottomSheet(onDismissRequest = dismiss) {
        val page = changes
        LazyColumn(Modifier.fillMaxHeight(0.82f).padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            item {
                Heading("Changes to review")
                Caption("Open the current task to make an edit. Marking a change as reviewed keeps its history and clears it on this device.")
            }
            if (page == null) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
            else {
                if (page.isEmpty()) item { Text("No changes waiting on this page") }
                items(page, key = { it.sequence }) { row ->
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        HorizontalDivider()
                        val actor = if (row.mine) "You" else "Another member"
                        Caption(row.name + " · " + actor + " · " + formatTime(row.whenMs, "d MMM HH:mm"))
                        Text(row.label, style = MaterialTheme.typography.titleMedium)
                        Text(row.proposed)
                        row.title?.let { Caption("Current title · " + it) }
                        row.item?.let { item ->
                            OutlinedButton(onClick = {
                                dismiss()
                                screen.open(ItemRef(row.archive, item, ""))
                            }) { Text("Open current task") }
                        }
                        TextButton(onClick = {
                            screen.execute {
                                screen.core.markReviewed(row.archive, row.operation)
                                changes = changes?.filterNot { it.sequence == row.sequence }
                            }
                        }) { Text("Mark reviewed") }
                    }
                }
                if (page.size == 20) item {
                    TextButton(onClick = { before = page.lastOrNull()?.sequence }) { Text("Earlier changes") }
                }
                if (before != null) item { TextButton(onClick = { before = null }) { Text("Latest changes") } }
            }
        }
    }
}
