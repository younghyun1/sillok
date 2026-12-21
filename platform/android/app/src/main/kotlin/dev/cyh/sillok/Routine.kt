package dev.cyh.sillok

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.Composer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

private val presets = listOf(
    "Once", "Daily", "Hourly", "Weekly", "Interval", "Monthly", "Last weekday",
    "Yearly", "After completion", "Daily goal", "Weekly goal"
)

@Composable
fun Routine(screen: Screen, draft: Composer, shared: Boolean, apply: (Composer) -> Unit) {
    var advanced by remember { mutableStateOf(false) }
    var upcoming by remember { mutableStateOf(emptyList<String>()) }
    val fields = draft.fields
    val mode = draft.preset
    fun get(name: String) = fields[name].orEmpty()
    fun set(name: String, value: String) = apply(draft.copy(fields = fields + (name to value)))
    LaunchedEffect(mode, fields, draft.days, draft.follow, draft.last, draft.clearPauses) {
        delay(170)
        upcoming = try {
            screen.core.preview(draft)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            listOf(describe(error))
        }
    }
    Panel {
        Menu("Repeat · $mode", presets) {
            val choice = presets[it]
            if (choice == mode) return@Menu
            val unit = if (choice in listOf("Hourly", "Interval", "After completion")) "60" else "1"
            val days = if (choice == "Weekly" && draft.days.toInt() == 127) 31.toUByte() else draft.days
            val first = get("times").substringBefore(",").ifEmpty { "09:00" }
            val next = when (choice) {
                "Hourly" -> fields + mapOf("times" to "09:00", "windowEnd" to "17:00")
                "Once", "After completion", "Interval" -> fields + ("times" to first)
                else -> fields
            }
            apply(draft.copy(preset = choice, days = days, fields = next + ("step" to unit)))
        }
        DateControl("Start", get("start")) { set("start", it) }
        ReminderTimes(mode, get("times")) { set("times", it) }
        if (mode != "Once" && !mode.endsWith("goal")) {
            val interval = when (mode) {
                "Hourly", "Interval", "After completion" -> "Interval in minutes"
                "Weekly" -> "Repeat interval in weeks"
                "Monthly", "Last weekday" -> "Repeat interval in months"
                "Yearly" -> "Repeat interval in years"
                else -> "Repeat interval in days"
            }
            Field(interval, get("step")) { set("step", it) }
        }
        if (mode == "Interval") Field("Limit to hours starting at HH:mm", get("windowStart")) { set("windowStart", it) }
        if (mode == "Hourly" || mode == "Interval" && get("windowStart").isNotEmpty()) {
            TimeControl("Until", get("windowEnd")) { set("windowEnd", it) }
        }
        if (mode == "Weekly" || mode == "Hourly") {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                for ((label, mask) in listOf("Weekdays" to 31, "Weekend" to 96, "Every day" to 127)) {
                    FilterChip(draft.days.toInt() == mask, { apply(draft.copy(days = mask.toUByte())) },
                        label = { Text(label) })
                }
            }
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                listOf("Mon","Tue","Wed","Thu","Fri","Sat","Sun").forEachIndexed { index, label ->
                    val flag = 1 shl index
                    FilterChip(draft.days.toInt() and flag != 0,
                        { apply(draft.copy(days = (draft.days.toInt() xor flag).toUByte())) }, label = { Text(label) })
                }
            }
        }
        if (mode == "Yearly") Field("Month (1 to 12)", get("month")) { set("month", it) }
        if (mode == "Monthly" || mode == "Yearly") {
            Field("Day of month", get("monthDay")) { set("monthDay", it) }
            SwitchRow("Use last day when missing", draft.last) { apply(draft.copy(last = it)) }
        }
        if (mode.endsWith("goal")) Field("Target", get("target")) { set("target", it) }
        if (shared) Field("Anyone, each or member ID", get("assignee")) { set("assignee", it.lowercase()) }
        SwitchRow("Reminders", draft.enabled) { apply(draft.copy(enabled = it)) }
        if (draft.enabled) {
            SwitchRow("Strong alerts", draft.strong) { apply(draft.copy(strong = it)) }
            if (!screen.coverage.allowed || draft.strong && !screen.coverage.exact) AlertAccess(screen)
        }
        TextButton(onClick = { advanced = !advanced }) { Text(if (advanced) "Hide options" else "More options") }
        if (advanced) {
            Field("Time zone", get("zone")) { set("zone", it) }
            if (!shared && mode != "Interval" && mode != "After completion") SwitchRow("Follow me with confirmation", draft.follow) { apply(draft.copy(follow = it)) }
            DateControl("Through", get("through"), true) { set("through", it) }
            Field("Stop after this many times", get("count")) { set("count", it) }
            if (mode.startsWith("Weekly")) {
                val names = listOf("Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday")
                val start = get("weekStart").toIntOrNull()?.minus(1) ?: 0
                Menu("Week starts on " + names.getOrNull(start).orEmpty(), names) { set("weekStart", (it + 1).toString()) }
            }
            Field("Unit", get("unit")) { set("unit", it) }
            if (get("unit").isNotBlank()) {
                Field("Decimal places", get("scale")) { set("scale", it) }
                Field("Scaled units per check-in", get("amount")) { set("amount", it) }
            }
            SwitchRow("Quiet hours", draft.quiet) { apply(draft.copy(quiet = it)) }
            if (draft.quiet) {
                TimeControl("From", get("quietFrom")) { set("quietFrom", it) }
                TimeControl("To", get("quietUntil")) { set("quietUntil", it) }
                SwitchRow("Defer until quiet hours end", draft.defer) { apply(draft.copy(defer = it)) }
            }
            DateControl("Pause from", get("pauseFrom"), true) { set("pauseFrom", it) }
            DateControl("Pause through", get("pauseUntil"), true) { set("pauseUntil", it) }
            SwitchRow("Clear existing pauses", draft.clearPauses) { apply(draft.copy(clearPauses = it)) }
        }
        Heading("Next seven days")
        upcoming.forEach { Caption(it) }
    }
}

/** Keep all the other times when a single picker changes. Only goals may have zero alerts. */
@Composable
private fun ReminderTimes(mode: String, raw: String, apply: (String) -> Unit) {
    val multiple = mode !in listOf("Once", "Hourly", "Interval", "After completion")
    val optional = mode.endsWith("goal")
    val times = raw.split(",").map(String::trim).filter(String::isNotEmpty)
    if (!multiple) {
        TimeControl("First time", times.firstOrNull().orEmpty(), apply)
        return
    }
    times.forEachIndexed { index, value ->
        Row(verticalAlignment = Alignment.CenterVertically) {
            TimeControl(if (times.size == 1) "Time" else "Time ${index + 1}", value) { next ->
                apply(times.toMutableList().also { it[index] = next }.joinToString(","))
            }
            if (times.size > 1 || optional) {
                TextButton(onClick = { apply(times.filterIndexed { i, _ -> i != index }.joinToString(",")) }) {
                    Text("Remove")
                }
            }
        }
    }
    if (times.size < 96) TimeControl("Add time", "") { next -> apply((times + next).joinToString(",")) }
    if (optional) Caption("Times are optional. Extra reminders do not change the goal.")
}
