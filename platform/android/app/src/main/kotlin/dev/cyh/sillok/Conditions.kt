package dev.cyh.sillok

import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import dev.cyh.sillok.nativecore.*
import java.time.LocalDate

private fun label(field: MatchField) = field.name.lowercase().replaceFirstChar { it.uppercase() }
private fun label(clause: Clause) = when (clause) {
    Clause.ALL -> "All"
    Clause.ANY_MATCH -> "Any"
    Clause.EXCLUDE -> "Exclude"
}

private fun choices(field: MatchField): List<String> = when (field) {
    MatchField.FREQUENCY -> listOf("daily", "weekly", "monthly", "yearly", "once", "hourly", "elapsed", "after", "goal")
    MatchField.KIND -> listOf("task", "objective")
    MatchField.STATUS -> listOf("open", "active", "blocked", "completed")
    else -> emptyList()
}

@Composable
fun Conditions(screen: Screen, library: LibraryState, form: Definition, change: (Definition) -> Unit) {
    var clause by remember { mutableStateOf(Clause.ALL) }
    var field by remember { mutableStateOf(MatchField.RECURRING) }
    val options = choices(field)
    val labels = when (field) {
        MatchField.CATEGORY -> library.categories.filter { it.archive == form.archive }.map { it.key to it.name }
        MatchField.ARCHIVE -> library.archives.map { it.archive to it.name }
        else -> options.map { it to it.replaceFirstChar { c -> c.uppercase() } }
    }
    val now = LocalDate.now().toString()
    var value by remember(field) { mutableStateOf(if (field == MatchField.DUE) now else options.firstOrNull().orEmpty()) }
    var through by remember(field) { mutableStateOf(now) }
    val fields = MatchField.entries.filter { it != MatchField.ARCHIVE || form.archive == library.personal }
    val grouping = listOf("none", "archive", "parent", "day", "status")
    Menu("Group by · " + form.groupBy, grouping) { change(form.copy(groupBy = grouping[it])) }
    SwitchRow("Compact view", form.compact) { change(form.copy(compact = it)) }
    Caption(if (form.terms.isEmpty()) "No conditions. Includes all accessible rows in scope." else "Tap a condition to remove it.")
    form.terms.forEachIndexed { index, term ->
        val detail = when (term.field) {
            MatchField.CATEGORY -> library.categories.find { it.archive == form.archive && it.key == term.value }?.name ?: "Removed category"
            MatchField.ARCHIVE -> library.archives.find { it.archive == term.value }?.name ?: "Unavailable archive"
            MatchField.DUE -> term.value + " – " + term.through
            else -> term.value
        }
        TextButton(onClick = { change(form.copy(terms = form.terms.filterIndexed { i, _ -> i != index })) }) {
            Text("−  ${label(term.clause)} · ${label(term.field)} $detail")
        }
    }
    Menu("Match · " + label(clause), Clause.entries.map { label(it) }) { clause = Clause.entries[it] }
    Menu("Condition · " + label(field), fields.map { label(it) }) { field = fields[it] }
    when (field) {
        MatchField.RECURRING -> Unit
        MatchField.DUE -> {
            DateControl("From", value) { value = it }
            DateControl("Through", through) { through = it }
        }
        MatchField.PARENT -> ParentChoice(screen, form.archive, "", value) { value = it }
        MatchField.REPOSITORY, MatchField.TAG -> Field(label(field), value) { value = it }
        else -> Menu(labels.find { it.first == value }?.second ?: "Select value", labels.map { it.second }) {
            value = labels[it].first
        }
    }
    TextButton(enabled = form.terms.size < 64 && (field == MatchField.RECURRING || value.isNotBlank()), onClick = {
        val term = Criterion(clause, field, value.trim(), if (field == MatchField.DUE) through else "")
        if (term !in form.terms) change(form.copy(terms = form.terms + term))
    }) { Text("Add condition") }
}
