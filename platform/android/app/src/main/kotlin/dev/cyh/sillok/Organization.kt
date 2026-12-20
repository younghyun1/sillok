package dev.cyh.sillok

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import kotlinx.coroutines.CancellationException

@Composable
fun Organization(screen: Screen, library: LibraryState, close: () -> Unit) {
    val choices = listOf("Category", "Saved view", "Archive")
    val destinations = library.archives.filter { it.role in listOf("owner", "editor") }
    var type by remember { mutableIntStateOf(0) }
    var archive by remember {
        mutableStateOf(destinations.find { it.archive == screen.query.archive }?.archive ?: library.personal)
    }
    val current = destinations.find { it.archive == archive }
    val entries = (if (type == 0) library.categories else library.views).filter { it.archive == archive }
    var existing by remember(archive, type) { mutableStateOf<ItemRef?>(null) }
    var form by remember(archive, type, existing) { mutableStateOf<Definition?>(null) }
    var name by remember { mutableStateOf("") }
    var shared by remember { mutableStateOf(false) }
    var confirm by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var issue by remember(archive, type, existing) { mutableStateOf<String?>(null) }
    LaunchedEffect(archive, type, existing) {
        if (type == 2) return@LaunchedEffect
        try {
            form = screen.core.definition(archive, type == 1, existing)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            issue = describe(error)
        }
    }
    fun submit(remove: Boolean) {
        val input = form
        val target = existing
        val mode = type
        saving = true
        screen.execute {
            try {
                when {
                    mode == 2 -> screen.core.newArchive(name, shared)
                    remove && target != null -> {
                        screen.core.forget(target, mode == 1)
                        val q = screen.query
                        if (q.view == target.item && q.viewArchive == archive) {
                            screen.navigate(q.copy(view = "", viewArchive = "", cursor = null))
                        } else if (q.category == target.item && q.archive == archive) {
                            screen.navigate(q.copy(category = "", cursor = null))
                        }
                    }
                    input != null -> screen.core.organize(input)
                    else -> return@execute
                }
                close()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                issue = describe(error)
            } finally {
                saving = false
            }
        }
    }
    val valid = if (type == 2) name.isNotBlank() else current != null && !form?.name.isNullOrBlank()
    AlertDialog(onDismissRequest = { if (!saving) close() }, title = { Heading("Organize") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Menu(choices[type], choices) { type = it }
                if (type == 2) {
                    Field("Name", name) { name = it }
                    SwitchRow("Allow sharing", shared) { shared = it }
                    Caption("An archive stays on this device until you publish it in Settings.")
                } else {
                    Menu(current?.name ?: "Archive", destinations.map { it.name }) { archive = destinations[it].archive }
                    Menu(entries.find { it.key == existing?.item }?.name ?: "Create new",
                        listOf("Create new") + entries.map { it.name }) { index ->
                        existing = entries.getOrNull(index - 1)?.let { ItemRef(it.archive, it.key, it.version) }
                    }
                    if (current?.kind == "shared") Caption("Everyone in this shared list will see these changes.")
                    form?.let { value ->
                        key(archive, type, existing) { DefinitionFields(screen, library, value) { form = it } }
                    }
                    if (existing != null) TextButton(enabled = !saving, onClick = { confirm = true }) {
                        Text("Remove", color = MaterialTheme.colorScheme.error)
                    }
                }
                issue?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            Button(enabled = !saving && valid, onClick = { submit(false) }) { Text(if (existing == null) "Create" else "Save") }
        },
        dismissButton = { TextButton(enabled = !saving, onClick = close) { Text("Cancel") } }
    )
    if (confirm) Confirm("Remove ${form?.name.orEmpty()}?",
        if (type == 1) "Tasks remain in their archives." else
            "Tasks stay in place. Child categories move up one level. Views that use this category need repair.",
        "Remove", { confirm = false }) { submit(true) }
}

@Composable
private fun DefinitionFields(screen: Screen, library: LibraryState, form: Definition, change: (Definition) -> Unit) {
    val groups = library.categories.filter { it.archive == form.archive && it.key != form.original?.item }
    Field("Name", form.name) { change(form.copy(name = it)) }
    Field("Sort order", form.position) { change(form.copy(position = it)) }
    if (form.savedView) {
        Conditions(screen, library, form, change)
    } else {
        Field("Symbol", form.icon) { change(form.copy(icon = it)) }
        Field("Accent · #12665C", form.accent) { change(form.copy(accent = it)) }
        Menu(groups.find { it.key == form.parent }?.name ?: "Parent category", listOf("None") + groups.map { it.name }) {
            change(form.copy(parent = groups.getOrNull(it - 1)?.key.orEmpty()))
        }
    }
}
