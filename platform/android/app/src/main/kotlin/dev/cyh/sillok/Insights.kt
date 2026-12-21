package dev.cyh.sillok

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import java.time.LocalDate
import java.time.format.DateTimeFormatter

private fun summary(day: Daily) =
    "${day.done} done · ${day.missed} unlogged · ${day.skipped} skipped · ${day.paused} paused" +
        if (day.work > 0uL) " · ${day.work} work events" else ""

private fun displayDate(raw: String) = LocalDate.parse(raw).format(DateTimeFormatter.ofPattern("EEE, MMM d"))

@Composable
fun Insights(screen: Screen) {
    val report = screen.stats
    val query = screen.query
    val focused = query.only.isNotEmpty()
    val row = report?.chores?.find { it.archive == query.archive && it.item == query.only }
    var chorePage by remember(screen.dayCount, query.category, query.search, query.view) { mutableIntStateOf(0) }
    key(query.only, query.archive) {
        LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp),
                   contentPadding = PaddingValues(bottom = 16.dp)) {
            item {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (range in listOf(35 to "5 weeks", 91 to "13 weeks", 365 to "Year")) {
                        FilterChip(screen.dayCount == range.first, {
                            if (screen.dayCount != range.first) {
                                screen.dayCount = range.first
                                screen.stats = null
                                screen.load()
                            }
                        }, label = { Text(range.second) })
                    }
                }
            }
            if (focused) item {
                TextButton(onClick = screen::allCheckIns) { Text("‹ All check-ins") }
            }
            if (report == null) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
            else {
                if (report.incomplete) item { Caption("Partial report. Narrow filters to include all events.") }
                if (!focused) {
                    item {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Box(Modifier.weight(1f)) { Heading("Chore check-ins") }
                            TextButton(onClick = { screen.open(kind = "Chore") }) { Text("Add chore") }
                        }
                        val recent = report.days.takeLast(14)
                        if (report.chores.isNotEmpty() && recent.isNotEmpty()) {
                            Caption(displayDate(recent.first().date) + " to " + displayDate(recent.last().date) +
                                " · Totals for all ${report.days.size} days")
                            RecentDates(recent)
                        } else if (!report.moreChores) {
                            Caption("No chores here yet. Try one small action, like stretching after breakfast.")
                        }
                    }
                    val last = (report.chores.size - 1).coerceAtLeast(0) / 6
                    val current = chorePage.coerceIn(0, last)
                    val start = current * 6
                    val rows = report.chores.subList(start, minOf(start + 6, report.chores.size))
                    items(rows, key = { it.archive + it.item }) { chore -> ChoreButton(screen, chore) }
                    if (last > 0) item {
                        PageControls(current + 1, current > 0, current < last) { direction ->
                            chorePage = if (direction == 0) 0 else (current + direction).coerceIn(0, last)
                        }
                    }
                    if (report.chores.isNotEmpty()) item { Panel { ChoreKey() } }
                } else if (row != null) item {
                    Panel {
                        Heading(row.title)
                        Caption(row.totals())
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Button(onClick = { screen.showReportDay(LocalDate.now().toString()) }) { Text("Open today") }
                            OutlinedButton(onClick = { screen.open(ItemRef(row.archive, row.item, "")) }) { Text("Details") }
                            row.lastGap?.let { date ->
                                TextButton(onClick = { screen.showReportDay(date) }) { Text("Last gap · " + displayDate(date)) }
                            }
                        }
                        if (row.returns.toInt() > 0) {
                            val times = if (row.returns.toInt() == 1) "once" else "${row.returns} times"
                            Caption("You picked this up again $times after a break.")
                        } else if (row.lastGap != null) Caption("Your next check-in counts. Past gaps can stay as they are.")
                    }
                }
                if (report.moreChores) item { Caption("Some chores are hidden. Narrow your search or shorten the range.") }
                item {
                    Panel {
                        Heading(if (row != null) "Chore calendar" else if (focused) "One task" else "All scheduled times")
                        if (row == null) Caption("Darker cells show a larger share completed.")
                        CalendarGrid(report.days, row) { screen.showReportDay(it.date) }
                        if (row != null) ChoreKey()
                    }
                }
                item { Heading("By day") }
                itemsIndexed(report.days.asReversed(), key = { _, day -> day.date }) { index, day ->
                    val mark = row?.marks?.getOrNull(report.days.lastIndex - index)
                    Surface(onClick = { screen.showReportDay(day.date) }, shape = RoundedCornerShape(16.dp)) {
                        Column(Modifier.fillMaxWidth().padding(14.dp)) {
                            Row {
                                Text(displayDate(day.date), Modifier.weight(1f))
                                Text(mark?.description ?: day.percent?.let { "$it%" } ?: "No target")
                            }
                            Caption(summary(day))
                            if (day.late != 0uL || day.planned != 0uL) {
                                Caption("${day.late} late · ${day.planned} upcoming")
                            }
                        }
                    }
                }
            }
        }
    }
}
