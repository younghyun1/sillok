package dev.cyh.sillok

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import android.Manifest
import android.content.Intent
import android.content.ActivityNotFoundException
import androidx.core.net.toUri
import android.provider.Settings as AndroidSettings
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.AccountState
import dev.cyh.sillok.nativecore.LibraryState

@Composable
fun AlertAccess(screen: Screen) {
    val context = LocalContext.current
    val result = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        screen.reconcile(true)
    }
    fun launch(intent: Intent, fallback: String) {
        try {
            context.startActivity(intent)
        } catch (_: ActivityNotFoundException) {
            screen.issue = fallback
        } catch (_: SecurityException) {
            screen.issue = fallback
        }
    }
    val coverage = screen.coverage
    if (!coverage.allowed) {
        Caption("Reminders show the task title unless you hide details. Lock-screen text stays private. Manage sound in Android notification settings.")
        TextButton(
            onClick = { result.launch(Manifest.permission.POST_NOTIFICATIONS) }) { Text("Allow notifications") }
    }
    if (!coverage.allowed || coverage.incomplete) {
        TextButton(onClick = {
            launch(Intent(AndroidSettings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                putExtra(AndroidSettings.EXTRA_APP_PACKAGE, context.packageName)
            }, "Open notification channels in system settings.")
        }) { Text("Notification channels") }
    }
    if (!coverage.exact) {
        Caption("Strong alerts may arrive late without exact-alarm access. Ordinary reminders use flexible delivery.")
        TextButton(onClick = {
            val settings = Intent(AndroidSettings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM,
                "package:${context.packageName}".toUri())
            launch(settings, "Open Alarms & reminders in system settings.")
        }) { Text("Choose exact-alarm access") }
    }
}

@Composable
fun Settings(screen: Screen, library: LibraryState, openBrowser: (String) -> Unit) {
    var layers by remember { mutableStateOf(emptyList<String>()) }
    var diagnostics by remember { mutableStateOf(emptyList<String>()) }
    LaunchedEffect(screen.account) {
        try {
            layers = screen.core.security()
        } catch (error: java.util.concurrent.CancellationException) {
            throw error
        } catch (_: Exception) {
            layers = listOf("Unable to read the vault policy.")
        }
    }
    BackHandler { screen.settings = false }
    Column(Modifier.safeDrawingPadding().imePadding().padding(horizontal = 16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { screen.settings = false }) { Text("Back") }
            Spacer(Modifier.weight(1f))
            Button(onClick = { screen.lock() }) { Text("Lock Vault") }
        }
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 36.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Heading("Settings")
            Caption("Lock Vault to save or verify an encrypted backup with your offline key.")
            Panel {
                Heading("Reminders")
                if (!screen.app.trusted) Caption("Unlock again with background access to allow actions after restart.")
                val through = screen.coverage.last
                if (through != null) Caption("Scheduled through " + formatTime(through, "EEE d MMM · HH:mm"))
                if (screen.coverage.limited) Caption("Open the app to refill the next 48 notifications.")
                AlertAccess(screen)
                TextButton(onClick = { screen.reconcile(true) }) { Text("Refresh schedule") }
            }
            screen.account?.let { account ->
                Connection(screen, account, openBrowser)
                if (account.signedIn) {
                    Panel {
                        Heading("This device")
                        Caption("Compare this code with the device approving your access.")
                        Code(account.code)
                    }
                    Devices(screen)
                    Invitations(screen, account)
                    Sharing(screen, account, library)
                }
            }
            Panel {
                Heading("Encryption and sync policy")
                layers.forEach { Caption(it) }
            }
            Panel {
                Heading("On-device diagnostics")
                Row {
                    TextButton(onClick = { screen.execute { diagnostics = screen.core.diagnostics(false) } }) {
                        Text(if (diagnostics.isEmpty()) "Show events" else "Refresh")
                    }
                    if (diagnostics.isNotEmpty()) {
                        TextButton(onClick = { screen.execute { diagnostics = screen.core.diagnostics(true) } }) {
                            Text("Clear history")
                        }
                    }
                }
                diagnostics.forEach { Caption(it) }
            }
            Caption("Sillok 2.1.0 · Mobile preview")
        }
    }
}

@Composable
private fun Connection(screen: Screen, account: AccountState, openBrowser: (String) -> Unit) {
    var origin by remember { mutableStateOf(account.origin ?: "https://") }
    val token = remember { TextFieldState() }
    var strict by remember { mutableStateOf(if (account.origin == null) true else account.strict) }
    var logout by remember { mutableStateOf(false) }
    var push by remember { mutableStateOf(Push.enabled(screen.app)) }
    Panel {
        Heading(if (account.online) "Connected" else if (account.signedIn) "Offline" else "Sync")
        account.issue?.let { Caption(it.replace('_', ' ')) }
        if (!account.signedIn) {
            Field("Service URL", origin) { origin = it }
            Secret("Invitation or enrollment code", token)
            SwitchRow("Require hybrid TLS 1.3", strict) { strict = it }
            if (!strict) Caption("Compatibility mode can negotiate classical TLS 1.3.")
            Caption("Use a passkey or your account password and an authenticator code. Your vault password stays on this device.")
            Button(onClick = {
                screen.execute {
                    val url = screen.core.login(origin.trim(), strict, token.text.toString().trim())
                    token.clearText()
                    openBrowser(url)
                }
            }) { Text("Sign in with browser") }
            if (account.issue == "waiting_for_browser") TextButton(onClick = {
                screen.execute { screen.core.callback(null) }
            }) { Text("Cancel sign-in") }
        } else {
            Caption(account.origin.orEmpty() + if (account.strict) " · Hybrid TLS required" else " · Compatible TLS")
            if (account.online) Caption(if (account.activeQuic) "Live on QUIC"
                else if (account.quic) "QUIC unavailable. Live on HTTP/2." else "Live on HTTP/2")
            TextButton(onClick = {
                screen.execute { openBrowser(screen.core.login(account.origin.orEmpty(), account.strict, "")) }
            }) { Text("Verify again in browser") }
            account.origin?.let { pinned ->
                TextButton(onClick = { openBrowser("$pinned/signin/") }) { Text("Manage sign-in and recovery") }
            }
            SwitchRow("Try WebTransport over QUIC", account.quic) {
                screen.execute { screen.core.transport(it); screen.account = screen.core.account() }
            }
            Caption("HTTP/2 events are the default. Changing the live stream preserves the encrypted cursor.")
            if (Push.available) {
                SwitchRow("Allow Firebase wake hints", push) { enabled ->
                    screen.execute {
                        try {
                            Push.change(screen.app, enabled)
                        } finally {
                            push = Push.enabled(screen.app)
                        }
                    }
                }
                Caption("Google receives an installation ID and wake times. Delivery is best effort.")
            }
            Row {
                TextButton(onClick = { screen.execute { screen.core.synchronize(false) } }) { Text("Sync now") }
                TextButton(onClick = { logout = true }) { Text("Sign out") }
            }
        }
    }
    if (logout) Confirm("Sign out?", "Local items and unsent edits stay in the encrypted vault.",
        "Sign out", { logout = false }) {
        screen.execute {
            screen.core.logout()
            screen.account = screen.core.account()
        }
    }
}
