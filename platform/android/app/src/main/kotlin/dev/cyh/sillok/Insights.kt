package dev.cyh.sillok

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.Daily
import dev.cyh.sillok.nativecore.PaneKind

private fun summary(day: Daily) =
    "${day.done} done · ${day.missed} missed · ${day.skipped} skipped · ${day.paused} paused · ${day.work} work"

@Composable
fun Insights(screen: Screen) {
    val report = screen.stats
    var detail by remember { mutableStateOf<Daily?>(null) }
    LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (screen.query.only.isNotEmpty()) item {
            Row(Modifier.fillMaxWidth()) {
                Text(screen.page?.rows?.find { it.identity.archive == screen.query.archive && it.identity.item == screen.query.only }?.title
                    ?: "One task", Modifier.weight(1f), maxLines = 2)
                TextButton(onClick = { screen.navigate(screen.query.copy(only = "")) }) { Text("Entire archive") }
            }
        }
        item {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (range in listOf(35 to "5 weeks", 91 to "Quarter", 365 to "Year")) {
                    FilterChip(screen.dayCount == range.first, {
                        screen.dayCount = range.first
                        screen.load()
                    }, label = { Text(range.second) })
                }
            }
        }
        if (report == null) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
        else {
            if (report.incomplete) item { Caption("Partial report. Narrow filters to include all events.") }
            item {
                Panel {
                    Heading("Consistency")
                    Caption("Darker cells show a larger share completed. Open a date below for details.")
                    val weeks = remember(report) { report.days.chunked(7) }
                    Row(Modifier.horizontalScroll(rememberScrollState(), reverseScrolling = true),
                        horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        weeks.forEach { week ->
                            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                week.forEach { day ->
                                    val percent = day.percent
                                    val color = if (percent == null) MaterialTheme.colorScheme.surfaceContainer
                                        else MaterialTheme.colorScheme.secondary.copy(alpha = 0.18f + 0.0082f * percent.toFloat())
                                    Box(Modifier.size(if (screen.dayCount > 35) 15.dp else 24.dp)
                                        .background(color, RoundedCornerShape(5.dp)))
                                }
                            }
                        }
                    }
                }
            }
            item { Heading("By day") }
            items(report.days.asReversed(), key = { it.date }) { day ->
                Surface(onClick = { detail = day }, shape = RoundedCornerShape(16.dp)) {
                    Column(Modifier.fillMaxWidth().padding(14.dp).semantics(mergeDescendants = true) {
                        contentDescription = day.date + " " + summary(day)
                    }) {
                        Row {
                            Text(day.date, Modifier.weight(1f))
                            Text(day.percent?.let { "$it%" } ?: "No target")
                        }
                        Caption(summary(day))
                    }
                }
            }
        }
    }
    detail?.let { day ->
        Confirm(day.date, summary(day) + " · ${day.late} late · ${day.planned} upcoming",
            "Show day", { detail = null }) {
            screen.navigate(screen.query.copy(section = PaneKind.TODAY, date = day.date, cursor = null))
            screen.timeline = true
        }
    }
}
