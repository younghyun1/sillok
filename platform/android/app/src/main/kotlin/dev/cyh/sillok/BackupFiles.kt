package dev.cyh.sillok

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import android.net.Uri
import android.os.storage.StorageManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.io.IOException
import java.nio.file.Files
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

enum class BackupMode(val title: String) {
    Save("Back up vault"), Check("Verify backup"), Restore("Restore a lost device")
}

/** Only encrypted bytes pass through Android document providers. Keep
 * allocation independent of file size and leave space for the staged database. */
private suspend fun transfer(
    screen: Screen, mode: BackupMode, uri: Uri, password: String, recovery: String, replacement: String
) = withContext(Dispatchers.IO) {
    val resolver = screen.app.contentResolver
    val directory = Files.createTempDirectory(screen.app.cacheDir.toPath(), "backup-")
    val file = directory.resolve("vault.sillok").toFile()
    try {
        if (mode == BackupMode.Save) {
            screen.core.backupFile(file.absolutePath, password, recovery)
            val written = resolver.openOutputStream(uri, "wt")?.use { output ->
                file.inputStream().use { it.copyTo(output, 65536) }
            }
            if (written != file.length()) throw IOException("Incomplete export")
        } else {
            resolver.openInputStream(uri)?.use { input ->
                // Leave room for verification and publication without evicting other apps' caches.
                val storage = screen.app.getSystemService(StorageManager::class.java)
                    ?: throw IOException("Storage unavailable")
                val volume = storage.getUuidForPath(directory.toFile())
                val maximum = minOf(storage.getAllocatableBytes(volume), directory.toFile().usableSpace) / 3
                val buffer = ByteArray(65536)
                var total = 0L
                file.outputStream().use { output ->
                    while (true) {
                        val read = input.read(buffer)
                        if (read < 0) break
                        total += read
                        if (read == 0 || total > maximum) throw IOException("Insufficient storage")
                        output.write(buffer, 0, read)
                    }
                }
            } ?: throw IOException("Unavailable backup")
            if (mode == BackupMode.Check) screen.core.verifyBackup(file.absolutePath, recovery)
            else screen.core.restoreBackup(file.absolutePath, recovery, password, replacement)
        }
    } finally {
        Files.deleteIfExists(file.toPath())
        Files.deleteIfExists(directory)
    }
}

@Composable
fun BackupFiles(screen: Screen, mode: BackupMode, close: () -> Unit) {
    val recovery = remember { TextFieldState() }
    val password = remember { TextFieldState() }
    val repeat = remember { TextFieldState() }
    var kit by remember { mutableStateOf("") }
    val proof = remember { TextFieldState() }
    var retired by remember { mutableStateOf(false) }
    val restore = mode == BackupMode.Restore
    val verify = mode == BackupMode.Check

    val picked: (Uri?) -> Unit = { uri ->
        if (uri != null && !screen.opening) {
            screen.opening = true
            screen.execute {
                try {
                    transfer(screen, mode, uri, password.text.toString(), recovery.text.toString().trim().uppercase(), kit)
                    if (restore) screen.enrolled = true
                    screen.issue = when (mode) {
                        BackupMode.Save -> "Backup saved. Keep the recovery key separately."
                        BackupMode.Check -> "Backup verified. No profile was replaced."
                        BackupMode.Restore -> "Restore complete. Unlock with your new password and sign in to sync."
                    }
                    close()
                } finally {
                    screen.opening = false
                }
            }
        }
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream"), picked)
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument(), picked)
    BackHandler { if (!screen.opening) close() }
    Box(Modifier.fillMaxSize().safeDrawingPadding().imePadding(), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 480.dp).verticalScroll(rememberScrollState()).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(mode.title, style = MaterialTheme.typography.headlineMedium)
            Caption(when (mode) {
                BackupMode.Save -> "This file includes all archives and unsent changes. Keep the recovery key offline."
                BackupMode.Check -> "Run an offline restore drill in temporary storage. Your vault stays untouched."
                BackupMode.Restore -> "Restore only to replace the original device. To add a second device, create a new vault and pair it."
            })
            if (screen.opening) {
                LinearProgressIndicator(Modifier.fillMaxWidth())
                Caption("Verifying encrypted backup…")
            } else {
                Secret("Offline recovery key", recovery)
                if (!verify) Secret(if (restore) "New password" else "Current vault password", password)
                if (restore) {
                    Secret("Repeat new password", repeat)
                    SwitchRow("The original installation will stay offline", retired) { retired = it }
                    if (kit.isEmpty()) {
                        OutlinedButton(onClick = { screen.execute { kit = screen.core.newKit() } }) {
                            Text("Generate replacement recovery key")
                        }
                    } else {
                        Caption("Keep this new key separate. The earlier key still opens the backup.")
                        SelectionContainer { Text(kit) }
                        Secret("Final eight characters of new key", proof)
                    }
                }
                Button(onClick = {
                    if (mode == BackupMode.Save) save.launch("Sillok.sillok")
                    else open.launch(arrayOf("*/*"))
                }, enabled = recovery.text.trim().length == 52 && (verify || password.text.isNotEmpty()) &&
                    (!restore || (password.text.trim().length >= 15 && password.text.contentEquals(repeat.text) && retired &&
                        proof.text.length == 8 && kit.endsWith(proof.text, ignoreCase = true)))
                ) { Text(if (mode == BackupMode.Save) "Save encrypted file…" else "Choose a .sillok file…") }
                TextButton(onClick = close) { Text("Back") }
            }
        }
    }
}
