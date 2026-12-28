package dev.cyh.sillok

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

@Composable
fun Gate(screen: Screen) {
    var backup by remember { mutableStateOf<BackupMode?>(null) }
    val mode = backup
    if (mode != null) {
        BackupFiles(screen, mode) { backup = null }
        return
    }
    val enrolled = screen.enrolled
    var recovery by remember { mutableStateOf(false) }
    var kit by remember { mutableStateOf("") }
    val proof = remember { TextFieldState() }
    val password = remember { TextFieldState() }
    val repeat = remember { TextFieldState() }
    val prior = remember { TextFieldState() }
    var background by remember { mutableStateOf(true) }
    val fresh = enrolled == false || recovery
    Box(Modifier.fillMaxSize().safeDrawingPadding().imePadding(), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 480.dp).verticalScroll(rememberScrollState()).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Image(painterResource(R.drawable.sillok), null, Modifier.size(84.dp))
            Text("Sillok", style = MaterialTheme.typography.headlineLarge, fontWeight = FontWeight.Bold)
            if (enrolled == null || screen.opening) {
                LinearProgressIndicator(Modifier.fillMaxWidth())
                Caption("Opening local vault…")
            } else {
                Heading(if (recovery) "Recover this vault" else if (fresh) "Create a local vault" else "Unlock your vault")
                if (recovery) Caption("Recovery replaces the database key and signs this device out locally. Sign in again to end its old server sessions. Keep the old key for earlier backups.")
                if (recovery) Secret("Current recovery key", prior)
                Secret(if (fresh) "New password · 15+ characters" else "Password", password)
                if (fresh) {
                    Secret("Repeat password", repeat)
                    if (kit.isEmpty()) {
                        OutlinedButton(onClick = {
                            screen.execute { kit = screen.core.newKit() }
                        }) { Text("Generate recovery key") }
                    } else {
                        Caption("Keep this key offline and separate from this device. It opens your local vault without the password.")
                        SelectionContainer { Text(kit, style = MaterialTheme.typography.bodyLarge) }
                        Secret("Final eight characters of the new key", proof)
                    }
                }
                SwitchRow("Stay unlocked for 24 hours", background) { background = it }
                Caption("Android Keystore can resume reminders and sync after restart until the 24 hours end. Lock Vault ends access early. Use test data pending independent review.")
                Button(onClick = {
                    screen.unlock(password.text.toString(), if (fresh) kit else null,
                        if (recovery) prior.text.toString().trim().uppercase() else null, background)
                    password.clearText()
                    repeat.clearText()
                    prior.clearText()
                }, modifier = Modifier.fillMaxWidth().heightIn(min = 50.dp),
                    enabled = password.text.isNotEmpty() && (!fresh || (password.text.trim().length >= 15 && password.text.contentEquals(repeat.text) && proof.text.length == 8 && kit.endsWith(proof.text, ignoreCase = true))) &&
                        (!recovery || prior.text.trim().length == 52)) {
                    Text(if (recovery) "Replace password and key" else if (fresh) "Create vault" else "Unlock")
                }
                if (!recovery) {
                    val option = if (enrolled) BackupMode.Save else BackupMode.Restore
                    Row {
                        TextButton(onClick = { backup = option }) { Text(option.title) }
                        TextButton(onClick = { backup = BackupMode.Check }) { Text(BackupMode.Check.title) }
                    }
                }
                if (enrolled) TextButton(onClick = {
                    recovery = !recovery
                    password.clearText()
                    repeat.clearText()
                    prior.clearText()
                    kit = ""
                    proof.clearText()
                }) { Text(if (recovery) "Back to password" else "Use recovery key") }
            }
        }
    }
}
