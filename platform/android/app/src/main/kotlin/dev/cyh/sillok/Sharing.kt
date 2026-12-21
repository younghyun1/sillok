package dev.cyh.sillok

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.unit.dp
import dev.cyh.sillok.nativecore.*
import kotlinx.coroutines.CancellationException

@Composable
fun Sharing(screen: Screen, account: AccountState, library: LibraryState) {
    var archive by remember { mutableStateOf(screen.query.archive.ifEmpty { library.personal }) }
    var enrollment by remember { mutableStateOf("") }
    var invite by remember { mutableStateOf(false) }
    var subject by remember { mutableStateOf("") }
    Panel {
        Heading("Archives")
        val book = library.archives.find { it.archive == archive }
        Menu(book?.name ?: "Choose archive", library.archives.map { it.name }) {
            archive = library.archives[it].archive
        }
        val destination = account.destinations.find { it.archive == archive }
        if (book != null) key(archive) { Manage(screen, book, destination, library) }
    }
    Panel {
        Heading("Account invitation")
        Caption("Create a private, single-use enrollment code. This does not share an archive.")
        Field("Provider subject, if known", subject) { subject = it }
        TextButton(onClick = { invite = true }) { Text("Create invitation") }
        if (enrollment.isNotEmpty()) {
            SelectionContainer { Text(enrollment) }
            TextButton(onClick = { enrollment = "" }) { Text("Hide code") }
        }
    }
    if (invite) Confirm("Create enrollment code?", "Anyone holding an unbound code may enroll one device.",
        "Create", { invite = false }) {
        screen.execute { enrollment = screen.core.inviteAccount(subject.trim()) }
    }
}

private data class Decision(val title: String, val detail: String, val apply: suspend () -> Unit)

@Composable
private fun Manage(screen: Screen, book: Book, destination: Destination?, library: LibraryState) {
    val id = book.archive
    var confirm by remember { mutableStateOf<Decision?>(null) }
    var members by remember { mutableStateOf(emptyList<Participant>()) }
    var approval by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var verified by remember { mutableStateOf("") }
    var permission by remember { mutableStateOf(Permission.PARTICIPANT) }
    var history by remember { mutableStateOf(GrantHistory.CURRENT) }
    val shared = book.kind == "shared"
    val published = destination?.published == true
    LaunchedEffect(id, destination, library.generation) {
        if (!published) return@LaunchedEffect
        members = try {
            screen.core.members(id)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            screen.issue = describe(error)
            emptyList()
        }
    }
    if (destination != null) {
        Caption("${destination.queued} queued · ${destination.applied} of ${destination.devices} devices applied")
        if (destination.isolated > 0) Text("${destination.isolated} edits isolated after membership changes")
        destination.issue?.let { Caption(it) }
    }
    if (!published && book.role == "owner") {
        Button(onClick = {
            confirm = Decision("Publish ${book.name}?", "Upload encrypted history. The service sees identifiers, sizes and timing.") {
                screen.core.publish(id)
            }
        }) { Text("Publish encrypted archive") }
    }
    for (peer in members) {
        Text(peer.role + " · " + peer.device.take(12))
        SelectionContainer { Caption(peer.account + " · " + peer.fingerprint) }
        if (peer.device != library.device) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (book.role == "owner") TextButton(onClick = {
                confirm = Decision("Remove device?", "Rotate future archive access. Past copies remain available to this device.") {
                    screen.core.remove(id, peer.account, peer.device)
                }
            }) { Text("Remove") }
            if (peer.account == library.account) TextButton(onClick = {
                confirm = Decision("Revoke device?", "Permanently disable this registration. Uploads pause until each owner rotates their keys.") {
                    screen.core.revoke(peer.device)
                }
            }) { Text("Revoke device") }
        }
    }
    if (shared && published && book.role == "owner") {
        for ((account, peers) in members.groupBy { it.account }) {
            if (account == library.account) continue
            val full = peers.all { it.full }
            val current = peers.first().role
            Caption("Account · $account · ${peers.size} devices")
            val choices = Permission.entries.filter { it.name.lowercase() != current.lowercase() && (it != Permission.OWNER || full) }
            Menu("Change role", choices.map { it.name.lowercase() }) { index ->
                val next = choices[index]
                confirm = Decision("Set role to ${next.name.lowercase()}?",
                    "Rotate keys for $account on all devices in ${book.name}. History access stays unchanged.") {
                    screen.core.changeAccess(id, book.epoch, account, next, false)
                }
            }
            if (full) TextButton(onClick = {
                confirm = Decision("Transfer ownership of ${book.name}?",
                    "Give $account ownership. Your account becomes an editor and keys rotate.") {
                    screen.core.changeAccess(id, book.epoch, account, Permission.OWNER, true)
                }
            }) { Text("Transfer ownership") }
            else Caption("Ownership requires full history on every device.")
        }
    }
    if (published && book.role == "owner") {
        TextButton(onClick = {
            confirm = Decision("Rotate keys?", "Issue a new archive key to the current membership.") {
                screen.core.rotate(id)
            }
        }) { Text("Rotate keys") }
        Heading(if (shared) "Invite device" else "Add my device")
        Field("Recipient device code", code) { code = it; verified = "" }
        Scan(screen) { code = it; verified = "" }
        TextButton(onClick = {
            val input = code
            screen.execute {
                val pin = screen.core.verify(input)
                if (input == code) verified = pin
            }
        }) { Text("Verify device") }
        if (verified.isNotEmpty()) {
            Caption("Verified · $verified")
            if (shared) {
                val roles = listOf(Permission.VIEWER, Permission.PARTICIPANT, Permission.EDITOR)
                Menu(permission.name.lowercase(), roles.map { it.name.lowercase() }) { permission = roles[it] }
                Menu("History · " + history.name.lowercase(), listOf("Current items", "Full history", "New items only")) {
                    history = listOf(GrantHistory.CURRENT, GrantHistory.FULL, GrantHistory.NEW)[it]
                }
            }
            val details = when (if (shared) history else GrantHistory.FULL) {
                GrantHistory.CURRENT -> "Visible items, categories, schedules and current context, then future changes."
                GrantHistory.NEW -> "A new, empty archive for future items. No existing items or context."
                GrantHistory.FULL -> "All past events, task bodies, corrections, completed and deleted items."
            }
            Caption(details)
            Button(onClick = {
                val target = code
                val role = if (shared) permission else Permission.OWNER
                val past = if (shared) history else GrantHistory.FULL
                confirm = Decision("Grant access to ${book.name}?",
                    "$verified · ${role.name} · ${members.size} current devices. $details Previously shared history cannot be recalled.") {
                    approval = screen.core.grant(id, target, role, past)
                    code = ""
                    verified = ""
                }
            }) { Text("Review grant") }
        }
        if (approval.isNotEmpty()) {
            Caption("Give this approval to the verified recipient through a separate channel.")
            Code(approval)
            TextButton(onClick = { approval = "" }) { Text("Hide code") }
        }
    }
    confirm?.let { choice ->
        Confirm(choice.title, choice.detail, "Confirm", { confirm = null }) {
            screen.execute {
                choice.apply()
                screen.account = screen.core.account()
            }
        }
    }
}
/** Confirm the exact public identifiers the account holder has reviewed. */
@Composable
fun Devices(screen: Screen) {
    var inventory by remember { mutableStateOf<DeviceList?>(null) }
    var confirm by remember { mutableStateOf<Decision?>(null) }
    Panel {
        Heading("Account devices")
        Caption("Verify again before changing access. Keep another owner device and a backup.")
        Button(onClick = {
            screen.execute { inventory = screen.core.inventory() }
        }) { Text("Refresh devices") }
        inventory?.devices?.forEach { row ->
            val label = if (row.current) "This device" else "Registered"
            Caption(label + " · " + formatTime(row.createdMs, "d MMM yyyy HH:mm"))
            SelectionContainer { Text(row.device + "\n" + row.fingerprint, style = MaterialTheme.typography.bodySmall) }
            if (!row.current) TextButton(onClick = {
                confirm = Decision("Permanently revoke this device?",
                    row.device + ". Uploads pause until each owner rotates their keys. Old copies stay readable.") {
                    screen.core.revoke(row.device)
                }
            }) { Text("Revoke device") }
        }
        inventory?.blocked?.forEach { entry ->
            Caption(entry.name + " · Uploads paused · " + entry.devices.size + " revoked")
            if (entry.owner) TextButton(onClick = {
                confirm = Decision("Rotate keys for " + entry.name + "?",
                    "Verify these device IDs before removal. Old sealed edits may stay isolated.\n" + entry.devices.joinToString("\n")) {
                    screen.core.retire(entry)
                }
            }) { Text("Review and rotate") }
            else Caption("An archive owner must rotate the key.")
        }
    }
    confirm?.let { choice ->
        Confirm(choice.title, choice.detail, "Confirm", { confirm = null }) {
            screen.execute {
                inventory = null
                choice.apply()
                inventory = screen.core.inventory()
                screen.account = screen.core.account()
            }
        }
    }
}
