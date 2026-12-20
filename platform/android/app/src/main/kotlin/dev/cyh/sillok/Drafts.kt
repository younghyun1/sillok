package dev.cyh.sillok

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import dev.cyh.sillok.nativecore.Composer
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

/** Keep one pending write per sheet. Finish it before committing or removing the slot. */
fun Screen.retain(draft: Composer) {
    if (saving) return
    editor = draft
    pendingDraft?.cancel()
    pendingDraft = execute {
        delay(500)
        if (editor === draft && !saving) core.keepDraft(draft)
    }
}

fun Screen.dismissEdit(keep: Boolean) {
    val draft = editor ?: return
    if (saving) return
    saving = true
    execute {
        try {
            pendingDraft?.join()
            if (keep) core.keepDraft(draft) else core.discardDraft(draft.identity.archive, draft.slot)
            editor = null
            if (keep) notice = Notice("Draft on this device · Resume from Add")
        } finally {
            saving = false
        }
    }
}

@Composable
fun DraftMenu(screen: Screen, library: LibraryState, close: () -> Unit) {
    var rows by remember { mutableStateOf<List<SavedEdit>>(emptyList()) }
    var remove by remember { mutableStateOf<SavedEdit?>(null) }
    LaunchedEffect(library.generation) {
        try {
            rows = screen.core.drafts()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            screen.issue = describe(error)
        }
    }
    if (rows.isEmpty()) return
    Heading("Drafts on this device")
    val stamp = remember { DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT) }
    LazyColumn(Modifier.heightIn(max = 192.dp)) {
        items(rows, key = { it.slot }) { value ->
            Row(Modifier.fillMaxWidth()) {
                TextButton(modifier = Modifier.weight(1f), onClick = {
                    screen.execute {
                        val draft = screen.core.resumeDraft(value.archive, value.slot)
                        close()
                        screen.editor = draft
                    }
                }) {
                    Column(Modifier.fillMaxWidth()) {
                        Text(value.title.ifBlank { "Untitled" }, maxLines = 1)
                        val book = library.archives.find { it.archive == value.archive }
                        Caption("${book?.name.orEmpty()} · ${stamp.format(Date(value.modifiedMs))}")
                    }
                }
                TextButton(onClick = { remove = value }) { Text("Discard") }
            }
        }
    }
    remove?.let { row ->
        Confirm("Discard this draft?", row.title.ifBlank { "Untitled" }, "Discard", { remove = null }) {
            screen.execute {
                screen.core.discardDraft(row.archive, row.slot)
                rows = rows.filterNot { it.slot == row.slot }
            }
        }
    }
}

@Composable
fun ReviewEdit(screen: Screen, draft: Composer, apply: (Composer) -> Unit) {
    var review by remember(draft) { mutableStateOf<EditReview?>(null) }
    var copy by remember { mutableStateOf(false) }
    if (draft.identity.version.isEmpty()) return
    Row {
        TextButton(onClick = {
            screen.execute {
                val preview = screen.core.compareEdit(draft)
                if (screen.editor == draft) review = preview
            }
        }) { Text("Compare changes") }
        TextButton(onClick = { copy = true }) { Text("Private copy") }
    }
    review?.let { result ->
        Panel {
            if (result.changes.isEmpty()) Text("No newer edits on this device.")
            else {
                Heading("Current values")
                result.changes.forEach { Text(it) }
                Text(if (result.overlap) "Keep your overlapping fields and include other updates. Review before saving."
                    else "Combine independent edits and review before saving.")
                Button(onClick = { review = null; apply(result.proposal) }) { Text("Apply to draft") }
            }
            TextButton(onClick = { review = null }) { Text("Close comparison") }
        }
    }
    if (copy) Confirm("Create a private draft?", "The original stays in its archive. The new draft in Personal has no parent, categories, history or active alarms.", "Copy", { copy = false }) {
        screen.execute {
            val value = screen.core.privateCopy(draft)
            if (screen.editor == draft) apply(value)
        }
    }
}
