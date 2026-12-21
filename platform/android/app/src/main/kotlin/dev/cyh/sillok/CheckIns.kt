package dev.cyh.sillok

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.time.DayOfWeek
import kotlin.math.min

internal val ChoreMark.description: String get() = when (this) {
    ChoreMark.REST -> "Not scheduled"
    ChoreMark.PAUSED -> "Paused"
    ChoreMark.SKIPPED -> "Skipped"
    ChoreMark.PLANNED -> "Upcoming"
    ChoreMark.OPEN -> "Still open"
    ChoreMark.GAP -> "Gap"
    ChoreMark.PARTIAL -> "Partial"
    ChoreMark.DONE -> "Done"
}

internal fun ChoreRow.totals(): String {
    val days = if (checked.toInt() == 1) "day" else "days"
    val misses = if (gaps.toInt() == 1) "gap" else "gaps"
    return "$checked $days checked in · $gaps $misses"
}

/** A single surface is the touch target. Each mark has a shape as well as a color. */
@Composable
private fun Tile(mark: ChoreMark?, modifier: Modifier, percent: ULong? = null) {
    val colors = MaterialTheme.colorScheme
    Canvas(modifier) {
        val bg = when (mark) {
            ChoreMark.DONE -> colors.secondary
            ChoreMark.PARTIAL, ChoreMark.OPEN -> colors.secondaryContainer
            ChoreMark.GAP -> colors.errorContainer
            null -> percent?.let { colors.secondary.copy(alpha = 0.18f + 0.0082f * it.toFloat()) }
                ?: colors.surfaceContainer
            else -> colors.surfaceContainer
        }
        val fg = when (mark) {
            ChoreMark.DONE -> colors.onSecondary
            ChoreMark.GAP -> colors.onErrorContainer
            ChoreMark.PARTIAL, ChoreMark.OPEN -> colors.onSecondaryContainer
            else -> colors.onSurfaceVariant
        }
        val r = min(size.minDimension * 0.29f, 7.dp.toPx())
        val width = min(1.7.dp.toPx(), r * 0.45f)
        val curve = CornerRadius(min(5.dp.toPx(), r))
        fun point(x: Float, y: Float) = center + Offset(r * x, r * y)
        fun line(x: Float, y: Float, a: Float, b: Float) = drawLine(fg, point(x, y), point(a, b), width)
        drawRoundRect(bg, cornerRadius = curve)
        when (mark) {
            ChoreMark.DONE -> {
                line(-0.9f, 0f, -0.2f, 0.65f)
                line(-0.25f, 0.65f, 0.95f, -0.7f)
            }
            ChoreMark.GAP -> {
                drawRoundRect(fg, cornerRadius = curve, style = Stroke(width * 0.65f))
                line(-0.6f, -0.6f, 0.6f, 0.6f)
                line(0.6f, -0.6f, -0.6f, 0.6f)
            }
            ChoreMark.OPEN -> drawCircle(fg, r * 0.82f, style = Stroke(width))
            ChoreMark.PARTIAL -> {
                drawCircle(fg, r * 0.82f, style = Stroke(width))
                drawRect(fg, point(-0.58f, -0.62f), Size(r * 0.58f, r * 1.24f))
            }
            ChoreMark.SKIPPED -> line(-0.55f, 0.8f, 0.55f, -0.8f)
            ChoreMark.PAUSED -> {
                line(-0.36f, -0.7f, -0.36f, 0.7f)
                line(0.36f, -0.7f, 0.36f, 0.7f)
            }
            ChoreMark.PLANNED -> drawCircle(fg, r * 0.38f)
            ChoreMark.REST, null -> Unit
        }
    }
}

/** Match the tiles' padding. Keep the full range caption when large type would clip the scale. */
@Composable
internal fun RecentDates(days: List<Daily>) {
    val scale = LocalDensity.current.fontScale
    BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal = 14.dp)) {
        if (maxWidth >= ((15f * scale + 3f) * days.size).dp) {
            Row(Modifier.fillMaxWidth().padding(top = 8.dp).clearAndSetSemantics {},
                horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                for (day in days) Text(day.date.takeLast(2), Modifier.weight(1f),
                    textAlign = TextAlign.Center, style = MaterialTheme.typography.labelSmall, maxLines = 1)
            }
        }
    }
}

@Composable
internal fun ChoreButton(screen: Screen, row: ChoreRow) {
    val archive = screen.library?.archives?.find { it.archive == row.archive }?.name
    Surface(onClick = {
        screen.navigate(screen.query.copy(archive = row.archive, only = row.item, cursor = null))
    }, shape = RoundedCornerShape(16.dp)) {
        Column(Modifier.fillMaxWidth().padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(row.title, style = MaterialTheme.typography.titleMedium, maxLines = 2)
            Caption(listOfNotNull(archive, row.totals()).joinToString(" · "))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                for (mark in row.marks.takeLast(14)) Tile(mark, Modifier.weight(1f).height(22.dp))
            }
        }
    }
}

@Composable
internal fun ChoreKey() {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (mark in ChoreMark.entries.reversed()) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Tile(mark, Modifier.size(16.dp))
                Spacer(Modifier.width(5.dp))
                Caption(mark.description)
            }
        }
    }
    Caption("A gap is a past scheduled day with no check-in. Partial days count as checked in.")
}

@Composable
internal fun CalendarGrid(days: List<Daily>, row: ChoreRow?, select: (Daily) -> Unit) {
    val first = days.firstOrNull() ?: return
    val locale = LocalConfiguration.current.locales[0]
    val weekStart = DayOfWeek.MONDAY
    var compact by remember { mutableStateOf(false) }
    if (days.size > 31) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilterChip(!compact, { compact = false }, label = { Text("Months") })
        FilterChip(compact, { compact = true }, label = { Text("Heatmap") })
    }
    if (!compact || days.size <= 31) {
        MonthGrid(days, row, select)
        return
    }
    val date = LocalDate.parse(first.date)
    val leading = (date.dayOfWeek.value - weekStart.value + 7) % 7
    val weeks = (leading + days.size + 6) / 7
    val month = remember(locale) { DateTimeFormatter.ofPattern("MMM d", locale) }
    val spoken = remember(locale) { DateTimeFormatter.ofPattern("EEEE, MMMM d, yyyy", locale) }
    Row {
        Column {
            Spacer(Modifier.height(28.dp))
            repeat(7) { weekday ->
                Box(Modifier.height(48.dp).padding(end = 6.dp), contentAlignment = Alignment.CenterStart) {
                    Caption(weekStart.plus(weekday.toLong()).getDisplayName(TextStyle.SHORT, locale))
                }
            }
        }
        // Keep the newest week visible on entry, including in a leap year.
        LazyRow(reverseLayout = true) {
            items(weeks) { offset ->
                val start = 7 * (weeks - offset - 1) - leading
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(Modifier.height(28.dp), contentAlignment = Alignment.Center) {
                        Caption(month.format(date.plusDays(start.coerceAtLeast(0).toLong())))
                    }
                    repeat(7) { weekday ->
                        val index = start + weekday
                        val day = days.getOrNull(index)
                        if (day == null) Spacer(Modifier.size(48.dp))
                        else {
                            val mark = row?.marks?.getOrNull(index)
                            val label = spoken.format(date.plusDays(index.toLong())) + ", " +
                                (mark?.description ?: day.percent?.let { "$it%" } ?: "No target")
                            Surface(onClick = { select(day) }, modifier = Modifier.size(48.dp),
                                shape = RoundedCornerShape(8.dp)) {
                                Column(Modifier.clearAndSetSemantics { contentDescription = label },
                                    horizontalAlignment = Alignment.CenterHorizontally) {
                                    Tile(mark, Modifier.size(42.dp, 24.dp).padding(2.dp), day.percent)
                                    Caption(day.date.takeLast(2))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Keep the exact day index for selecting a mark, even on the two partial months of a report. */
@Composable
private fun MonthGrid(days: List<Daily>, row: ChoreRow?, select: (Daily) -> Unit) {
    val locale = LocalConfiguration.current.locales[0]
    val slices = remember(days) { days.indices.groupBy { days[it].date.take(7) }.values.toList() }
    var position by remember(days.first().date, days.last().date) { mutableIntStateOf(slices.lastIndex) }
    val indices = slices.getOrNull(position) ?: return
    val first = LocalDate.parse(days[indices.first()].date)
    val leading = first.dayOfWeek.value - 1
    val title = remember(locale) { DateTimeFormatter.ofPattern("LLLL yyyy", locale) }
    val spoken = remember(locale) { DateTimeFormatter.ofPattern("EEEE, MMMM d, yyyy", locale) }
    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
        TextButton(enabled = position > 0, onClick = { position-- }) { Text("Previous") }
        Text(first.format(title), modifier = Modifier.weight(1f), textAlign = TextAlign.Center)
        TextButton(enabled = position < slices.lastIndex, onClick = { position++ }) { Text("Next") }
    }
    Row(Modifier.fillMaxWidth()) {
        for (day in DayOfWeek.values()) {
            Text(day.getDisplayName(TextStyle.SHORT, locale), Modifier.weight(1f),
                style = MaterialTheme.typography.labelSmall, textAlign = TextAlign.Center, maxLines = 1)
        }
    }
    repeat((indices.size + leading + 6) / 7) { week ->
        Row(Modifier.fillMaxWidth()) {
            repeat(7) { col ->
                val index = indices.getOrNull(week * 7 + col - leading)
                if (index == null) {
                    Spacer(Modifier.weight(1f))
                } else {
                    val day = days[index]
                    val mark = row?.marks?.getOrNull(index)
                    val date = first.plusDays((index - indices.first()).toLong())
                    val label = date.format(spoken) + ", " +
                        (mark?.description ?: day.percent?.let { "$it%" } ?: "No target")
                    Surface(onClick = { select(day) }, modifier = Modifier.weight(1f).heightIn(min = 50.dp),
                        shape = RoundedCornerShape(6.dp)) {
                        Column(Modifier.clearAndSetSemantics { contentDescription = label },
                            horizontalAlignment = Alignment.CenterHorizontally) {
                            Tile(mark, Modifier.fillMaxWidth().height(24.dp).padding(2.dp), day.percent)
                            Caption(date.dayOfMonth.toString())
                        }
                    }
                }
            }
        }
    }
}
