package dev.cyh.sillok

import android.app.DatePickerDialog
import android.app.TimePickerDialog
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import dev.cyh.sillok.nativecore.Composer
import java.time.LocalDate
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

@Composable
fun EditorScreen(screen: Screen, library: LibraryState, draft: Composer) {
    var changed by rememberSaveable { mutableStateOf(false) }
    var discard by remember { mutableStateOf(false) }
    var approval by remember { mutableStateOf<String?>(null) }
    val book = library.archives.find { it.archive == draft.identity.archive }
    fun apply(value: Composer) {
        changed = true
        screen.retain(value)
    }
    fun close() {
        if (screen.saving) return
        if (changed) discard = true else screen.editor = null
    }
    BackHandler { close() }
    Column(Modifier.safeDrawingPadding().imePadding().padding(horizontal = 16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = ::close) { Text("Cancel") }
            Text(book?.name.orEmpty(), modifier = Modifier.weight(1f), maxLines = 1)
            Button(enabled = !screen.saving && draft.title.isNotBlank(), onClick = {
                when {
                    draft.revision != null && draft.kind != "Chore" -> approval = "Stop this routine and cancel its future reminders?"
                    book?.kind == "shared" && draft.identity.version.isEmpty() -> approval = "Share this new item with everyone in this archive?"
                    else -> screen.save()
                }
            }) {
                Text(if (screen.saving) "Saving…" else "Save")
            }
        }
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 48.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (book?.kind == "shared") Caption("Shared archive · Everyone here can see saved changes")
            ReviewEdit(screen, draft, ::apply)
            if (draft.explanation.isNotEmpty()) {
                var expanded by remember(draft.identity) { mutableStateOf(false) }
                TextButton(onClick = { expanded = !expanded }) {
                    Text(if (expanded) "Hide reminder details" else "Explain this reminder")
                }
                if (expanded) draft.explanation.forEach { Text(it, style = MaterialTheme.typography.bodyMedium) }
            }
            val kinds = listOf("Task", "Chore", "Objective", "Log")
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                kinds.filter { it != "Log" || draft.identity.version.isEmpty() }.forEach { kind ->
                    FilterChip(draft.kind == kind, { apply(draft.copy(kind = kind)) }, label = { Text(kind) })
                }
            }
            Field("Title", draft.title) { apply(draft.copy(title = it)) }
            if (draft.kind == "Chore") {
                if (draft.identity.version.isEmpty()) {
                    Caption("Link a small action to a routine, like stretching after breakfast.")
                }
                Routine(screen, draft, book?.kind == "shared", ::apply)
            } else {
                DateControl("Due", draft.due, optional = true) { apply(draft.copy(due = it)) }
            }
            Panel {
                val states = listOf("Open", "Active", "Blocked", "Completed")
                if (draft.kind != "Log") Menu("Status · ${draft.status}", states) {
                    apply(draft.copy(status = states[it]))
                }
                ParentChoice(screen, draft.identity.archive, draft.identity.item, draft.parent) { apply(draft.copy(parent = it)) }
                val groups = library.categories.filter { it.archive == draft.identity.archive }
                if (groups.isNotEmpty()) {
                    Caption("Categories")
                    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        groups.forEach { category ->
                            val on = category.key in draft.categories
                            FilterChip(on, { apply(draft.copy(categories =
                                if (on) draft.categories - category.key else draft.categories + category.key)) },
                                label = { Text(category.name) })
                        }
                    }
                }
                Field("Tags, comma separated", draft.tags) { apply(draft.copy(tags = it)) }
                Field("Purpose", draft.purpose) { apply(draft.copy(purpose = it)) }
                Field("Notes", draft.note, multi = true) { apply(draft.copy(note = it)) }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Field("Icon", draft.icon, Modifier.weight(1f)) { apply(draft.copy(icon = it)) }
                    Field("Accent #RRGGBB", draft.accent, Modifier.weight(2f)) { apply(draft.copy(accent = it)) }
                }
            }
        }
    }
    approval?.let { message -> Confirm("Save changes?", message, "Save", { approval = null }) { screen.save() } }
    if (discard) AlertDialog(onDismissRequest = { discard = false }, title = { Text("Keep a draft?") },
        text = { Text("Resume from Add on this device. Drafts are private and do not schedule reminders.") },
        confirmButton = { Button(onClick = { discard = false; screen.dismissEdit(true) }) { Text("Keep draft") } },
        dismissButton = {
            TextButton(onClick = { discard = false; screen.dismissEdit(false) }) { Text("Discard") }
            TextButton(onClick = { discard = false }) { Text("Keep editing") }
        })
}

@Composable
fun DateControl(label: String, value: String, optional: Boolean = false, set: (String) -> Unit) {
    val context = LocalContext.current
    Row(verticalAlignment = Alignment.CenterVertically) {
        OutlinedButton(onClick = {
            val date = try { LocalDate.parse(value) } catch (_: DateTimeParseException) { LocalDate.now() }
            DatePickerDialog(context, { _, year, month, day ->
                set(LocalDate.of(year, month + 1, day).toString())
            }, date.year, date.monthValue - 1, date.dayOfMonth).show()
        }) { Text("$label · " + value.ifEmpty { "Choose date" }) }
        if (optional && value.isNotEmpty()) TextButton(onClick = { set("") }) { Text("Clear") }
    }
}

@Composable
fun TimeControl(label: String, value: String, set: (String) -> Unit) {
    val context = LocalContext.current
    OutlinedButton(onClick = {
        val time = try { LocalTime.parse(value.substringBefore(",")) } catch (_: DateTimeParseException) { LocalTime.now() }
        TimePickerDialog(context, { _, hour, minute ->
            set(LocalTime.of(hour, minute).format(DateTimeFormatter.ofPattern("HH:mm")))
        }, time.hour, time.minute, android.text.format.DateFormat.is24HourFormat(context)).show()
    }) { Text("$label · " + value.ifEmpty { "Choose time" }) }
}

@Composable
fun ParentChoice(screen: Screen, archive: String, excluding: String, parent: String, select: (String) -> Unit) {
    var active by remember { mutableStateOf(false) }
    var search by remember { mutableStateOf("") }
    var choices by remember { mutableStateOf(emptyList<TaskRow>()) }
    LaunchedEffect(active, search, archive, excluding) {
        if (!active) return@LaunchedEffect
        delay(150)
        try {
            val request = Browse(PaneKind.ALL, screen.query.date, screen.query.zone, search, SearchScope.SUMMARY,
                archive, "", "", "", "", "", null)
            choices = screen.core.agenda(request).rows.filter { it.objective && it.identity.item != excluding }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            screen.issue = describe(error)
        }
    }
    TextButton(onClick = { active = !active }) {
        val selected = choices.find { it.identity.item == parent }?.title
        Text(if (parent.isBlank()) "Choose parent" else "Parent · " + (selected ?: parent.take(8)))
    }
    if (active) {
        Field("Find objective", search) { search = it }
        Menu("Choose objective", listOf("No parent") + choices.map { it.title }) {
            select(choices.getOrNull(it - 1)?.identity?.item.orEmpty())
            active = false
        }
    }
}
