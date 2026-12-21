package dev.cyh.sillok

import android.app.DatePickerDialog
import android.app.TimePickerDialog
import android.text.format.DateFormat
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneId

data class SnoozeChoice(val slot: Occurrence, val bounds: DelayRange)

fun Screen.chooseSnooze(slot: Occurrence) {
    execute {
        val bounds = core.snoozeRange(slot.token)
        if (library != null) delayChoice = SnoozeChoice(slot, bounds)
    }
}

@Composable
fun Snooze(screen: Screen, choice: SnoozeChoice) {
    val bounds = choice.bounds
    val context = LocalContext.current
    fun cancel() { screen.delayChoice = null }
    fun save(at: Long) {
        if (screen.delayChoice !== choice) return
        if (at <= maxOf(bounds.afterMs, System.currentTimeMillis()) || at > bounds.throughMs) {
            screen.issue = "Choose a future time within the displayed range."
            return
        }
        cancel()
        screen.execute {
            val token = choice.slot.token
            val id = screen.core.snoozeUntil(token, at)
            screen.notice = Notice("Snoozed until " + formatTime(at, "EEE HH:mm")) {
                screen.execute { screen.core.record(token, CheckIn.UNDO, 1u, id) }
            }
        }
    }
    fun custom() {
        val zone = ZoneId.systemDefault()
        val initial = Instant.ofEpochMilli(minOf(bounds.throughMs, bounds.afterMs + 600_000L)).atZone(zone)
        val date = DatePickerDialog(context, { _, year, month, day ->
            TimePickerDialog(context, { _, hour, minute ->
                val local = LocalDateTime.of(year, month + 1, day, hour, minute)
                val offset = zone.rules.getValidOffsets(local).singleOrNull()
                if (offset == null) screen.issue = "This time repeats or is skipped. Choose another."
                else save(local.toInstant(offset).toEpochMilli())
            }, initial.hour, initial.minute, DateFormat.is24HourFormat(context)).show()
        }, initial.year, initial.monthValue - 1, initial.dayOfMonth)
        date.datePicker.minDate = bounds.afterMs
        date.datePicker.maxDate = bounds.throughMs
        date.datePicker.firstDayOfWeek = java.util.Calendar.MONDAY
        date.show()
    }
    AlertDialog(onDismissRequest = ::cancel, title = { Text("Snooze this reminder") }, text = {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Caption(if (bounds.constrained) "Longer delays stop at the next schedule boundary, " +
                formatTime(bounds.throughMs, "EEE d MMM · HH:mm") else "Choose a time within one week.")
            for (minutes in listOf(5, 10, 30)) {
                val at = bounds.afterMs + minutes * 60_000L
                if (at < bounds.throughMs) TextButton(onClick = { save(at) }) {
                    Text("$minutes min · " + formatTime(at))
                }
            }
            if (bounds.throughMs <= bounds.afterMs + 1_800_000L) {
                TextButton(onClick = { save(bounds.throughMs) }) {
                    Text("Until " + formatTime(bounds.throughMs))
                }
            }
        }
    }, confirmButton = { TextButton(onClick = ::custom) { Text("Pick a time") } },
       dismissButton = { TextButton(onClick = ::cancel) { Text("Cancel") } })
}
