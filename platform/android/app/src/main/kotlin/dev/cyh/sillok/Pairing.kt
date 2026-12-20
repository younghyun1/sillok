package dev.cyh.sillok

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import dev.cyh.sillok.nativecore.*
import kotlin.math.floor
import kotlin.math.sqrt

@Composable
fun Code(text: String) {
    val modules = remember(text) {
        try { qrModules(text) } catch (_: Exception) { byteArrayOf() }
    }
    if (modules.isNotEmpty()) Canvas(
        Modifier.size(244.dp).background(Color.White).semantics { contentDescription = "Verification QR code" }
    ) {
        val side = sqrt(modules.size.toDouble()).toInt()
        val step = floor(size.minDimension / (side + 8))
        val start = floor((size.minDimension - step * side) / 2)
        for (i in modules.indices) if (modules[i].toInt() != 0) {
            drawRect(Color.Black, Offset(start + i % side * step, start + i / side * step), Size(step, step))
        }
    }
    SelectionContainer { Caption(text) }
}

@Composable
fun Scan(screen: Screen, change: (String) -> Unit) {
    val context = LocalContext.current
    TextButton(onClick = {
        try {
            GmsBarcodeScanning.getClient(context).startScan()
                .addOnSuccessListener { barcode ->
                    barcode.rawValue?.takeIf { it.startsWith("sillok2/") && it.length < 512 }?.let(change)
                }
                .addOnFailureListener { screen.issue = "Scanner unavailable. Paste the verification code instead." }
        } catch (_: Exception) {
            screen.issue = "Scanner unavailable. Paste the verification code instead."
        }
    }) { Text("Scan QR code") }
}

@Composable
fun Invitations(screen: Screen, account: AccountState) {
    for (offer in account.offers) key(offer.stream) {
        var name by remember { mutableStateOf("") }
        var proof by remember { mutableStateOf("") }
        var kind by remember { mutableStateOf(BookKind.SHARED) }
        val choices = BookKind.entries
        Panel {
            Heading("Archive invitation")
            Text("${offer.role} · ${offer.history} · expires " + formatTime(offer.expiresMs, "d MMM"))
            Caption("From ${offer.issuer}")
            Field("Local archive name", name) { name = it }
            Menu(kind.name.lowercase(), choices.map { it.name.lowercase() }) { kind = choices[it] }
            Field("Grant code from the owner", proof) { proof = it }
            Scan(screen) { proof = it }
            Button(enabled = name.isNotBlank() && proof.isNotBlank(), onClick = {
                screen.execute {
                    screen.core.accept(offer.stream, proof, name, kind)
                    screen.account = screen.core.account()
                }
            }) { Text("Verify and accept") }
        }
    }
}
