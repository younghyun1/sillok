package dev.cyh.sillok

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private val daylight = lightColorScheme(
    primary = Color(0xFF005F95), onPrimary = Color.White,
    secondary = Color(0xFF006C5A), secondaryContainer = Color(0xFFCCF1E7),
    onSecondaryContainer = Color(0xFF004836), background = Color(0xFFF4F8FC),
    surface = Color(0xFFFFFFFF), onSurface = Color(0xFF122739),
    surfaceContainer = Color(0xFFEAF2F9), surfaceVariant = Color(0xFFEAF2F9),
    onSurfaceVariant = Color(0xFF506379), outlineVariant = Color(0xFFD7E3EC)
)
private val night = darkColorScheme(
    primary = Color(0xFF86CEFF), onPrimary = Color(0xFF003350),
    secondary = Color(0xFF77D9BE), secondaryContainer = Color(0xFF0B4C45),
    onSecondaryContainer = Color(0xFFBAF5E6), background = Color(0xFF0A151F),
    surface = Color(0xFF122331), onSurface = Color(0xFFEBF6FF),
    surfaceContainer = Color(0xFF1C3244), surfaceVariant = Color(0xFF1C3244),
    onSurfaceVariant = Color(0xFFAFC7D9), outlineVariant = Color(0xFF2F4453)
)

@Composable
fun SillokTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (isSystemInDarkTheme()) night else daylight, content = content)
}

@Composable
fun Caption(text: String, modifier: Modifier = Modifier) {
    Text(text, modifier, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
fun Heading(text: String) {
    Text(text, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.onSurface)
}

@Composable
fun Panel(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(modifier.fillMaxWidth(), shape = RoundedCornerShape(20.dp)) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp), content = content)
    }
}

@Composable
fun Field(label: String, value: String, modifier: Modifier = Modifier,
          multi: Boolean = false, edit: (String) -> Unit) {
    OutlinedTextField(value, edit, modifier.fillMaxWidth(), label = { Text(label) },
        singleLine = !multi, minLines = if (multi) 3 else 1,
        shape = RoundedCornerShape(14.dp))
}

/** Never place vault credentials in a saved activity bundle or expose clipboard actions. */
@Composable
fun Secret(label: String, state: TextFieldState) {
    OutlinedSecureTextField(state = state, modifier = Modifier.fillMaxWidth(),
        textObfuscationMode = TextObfuscationMode.Hidden,
        label = { Text(label) }, shape = RoundedCornerShape(14.dp))
}

@Composable
fun SwitchRow(label: String, enabled: Boolean, change: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f))
        Switch(enabled, change)
    }
}

@Composable
fun Menu(title: String, items: List<String>, modifier: Modifier = Modifier, choose: (Int) -> Unit) {
    var expanded by remember { mutableStateOf(false) }
    Box(modifier) {
        TextButton(onClick = { expanded = true }, enabled = items.isNotEmpty()) {
            Text("$title  ▾", maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        DropdownMenu(expanded, onDismissRequest = { expanded = false }, modifier = Modifier.heightIn(max = 380.dp)) {
            items.forEachIndexed { index, label ->
                DropdownMenuItem(text = { Text(label) }, onClick = { expanded = false; choose(index) })
            }
        }
    }
}

@Composable
fun Confirm(title: String, body: String, label: String, close: () -> Unit, accept: () -> Unit) {
    AlertDialog(onDismissRequest = close, title = { Text(title) }, text = { Text(body) },
        dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
        confirmButton = { Button(onClick = { close(); accept() }) { Text(label) } })
}

@Composable
fun Glyph(index: Int) {
    val tint = LocalContentColor.current
    Canvas(Modifier.size(24.dp)) {
        val s = size.minDimension / 24f
        fun line(x: Int, y: Int, x2: Int, y2: Int) =
            drawLine(tint, Offset(x*s,y*s), Offset(x2*s,y2*s), 2*s, StrokeCap.Round)
        when (index) {
            0 -> {
                drawCircle(tint, 9*s, style = Stroke(2*s))
                line(8,12,11,15)
                line(11,15,16,9)
            }
            1 -> for (y in listOf(5,12,19)) {
                line(4,y,5,y)
                line(10,y,20,y)
            }
            2 -> {
                drawCircle(tint, 9*s, style = Stroke(2*s))
                line(12,7,12,12)
                line(12,12,16,15)
            }
            else -> {
                line(5,19,5,12)
                line(12,19,12,5)
                line(19,19,19,9)
            }
        }
    }
}

fun formatTime(ms: Long, pattern: String = "HH:mm"): String =
    Instant.ofEpochMilli(ms).atZone(ZoneId.systemDefault()).format(DateTimeFormatter.ofPattern(pattern))
