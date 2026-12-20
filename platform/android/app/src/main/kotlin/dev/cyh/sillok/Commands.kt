package dev.cyh.sillok

import dev.cyh.sillok.nativecore.*
import java.time.LocalTime
import java.time.format.DateTimeFormatter

fun Screen.open(identity: ItemRef? = null, archive: String = "", kind: String? = null) {
    val source = identity?.archive ?: archive.ifEmpty { query.archive.ifEmpty { library?.personal.orEmpty() } }
    val time = LocalTime.now().plusMinutes(10).format(DateTimeFormatter.ofPattern("HH:mm"))
    execute {
        val draft = core.compose(source, identity?.item.orEmpty(), query.date, query.zone, time)
        editor = if (kind == null) draft else draft.copy(kind = kind)
    }
}

fun Screen.save() {
    if (saving) return
    val draft = editor ?: return
    saving = true
    execute {
        try {
            pendingDraft?.join()
            core.save(draft)
            editor = null
            notice = Notice("Saved")
            reconcile()
        } finally {
            saving = false
        }
    }
}

fun Screen.check(slot: Occurrence, action: CheckIn, amount: UInt) {
    execute {
        val id = core.record(slot.token, action, amount, null)
        val label = when (action) {
            CheckIn.DONE -> "Recorded"
            CheckIn.SKIP -> "Skipped once"
            CheckIn.SNOOZE -> "Snoozed"
            CheckIn.UNDO -> "Undone"
        }
        notice = if (action == CheckIn.UNDO) Notice(label) else Notice(label) {
            execute { core.record(slot.token, CheckIn.UNDO, amount, id) }
        }
    }
}

fun Screen.toggle(row: TaskRow) {
    val planned = row.slot
    if (planned != null && planned.available) {
        check(planned, CheckIn.DONE, row.amount)
    } else if (!row.scheduled && row.editable) {
        val old = when (row.status) {
            "Active" -> EditBatch.ACTIVATE
            "Blocked" -> EditBatch.BLOCK
            "Completed" -> EditBatch.COMPLETE
            else -> EditBatch.REOPEN
        }
        execute {
            val refs = core.patch(listOf(row.identity), if (row.completed) EditBatch.REOPEN else EditBatch.COMPLETE, "")
            notice = Notice(if (row.completed) "Reopened" else "Completed") {
                execute { core.patch(refs, old, "") }
            }
        }
    }
}

fun Screen.pick(item: ItemRef) {
    when {
        item in selected -> selected -= item
        selected.size >= 128 -> issue = "Select up to 128 items."
        selected.firstOrNull()?.archive?.let { it != item.archive } == true ->
            issue = "Choose items in the same archive."
        else -> selected += item
    }
}

fun Screen.batch(action: EditBatch, value: String = "") {
    val observed = selected
    execute {
        core.patch(observed, action, value)
        notice = Notice("Updated ${observed.size} items")
        selected = emptyList()
    }
}
