package dev.cyh.sillok

import android.content.pm.PackageManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.cyh.sillok.nativecore.*
import java.io.File
import java.nio.file.Files
import java.security.GeneralSecurityException
import java.time.LocalDate
import java.time.ZoneId
import java.util.UUID
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** Unique profiles and Keystore aliases. No app preferences or notification permissions needed. */
@RunWith(AndroidJUnit4::class)
class NativeTests {
    private lateinit var directory: File
    private lateinit var phone: Mobile
    private lateinit var device: DeviceKey
    private val password = "synthetic native account password"
    private val query = Browse(
        PaneKind.TODAY, LocalDate.now().toString(), ZoneId.systemDefault().id,
        "", SearchScope.SUMMARY, "", "", "", "", "", "", null
    )

    @Before
    fun setUp() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        directory = Files.createTempDirectory(context.cacheDir.toPath(), "sillok-test-").toFile().canonicalFile
        device = DeviceKey(context, directory, "dev.cyh.sillok.instrumented." + UUID.randomUUID())
        phone = Mobile(directory.path)
    }

    @After
    fun cleanUp() {
        try {
            if (::phone.isInitialized) phone.close()
        } finally {
            try {
                if (::device.isInitialized) device.erase()
            } finally {
                if (::directory.isInitialized) assertTrue(directory.deleteRecursively())
            }
        }
    }

    /** Read the installed package, including library manifest merges, without registering a device. */
    @Test
    fun deliveryFlavorMatchesRegistrationProtocol() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        val flags = PackageManager.GET_META_DATA or PackageManager.GET_PROVIDERS or PackageManager.GET_SERVICES
        val pkg = ctx.packageManager.getPackageInfo(ctx.packageName, PackageManager.PackageInfoFlags.of(flags.toLong()))
        val metadata = requireNotNull(pkg.applicationInfo).metaData
        val wake = pkg.services.orEmpty().singleOrNull { it.name == ctx.packageName + ".WakeService" }
        assertFalse(pkg.providers.orEmpty().any { it.name == "com.google.firebase.provider.FirebaseInitProvider" })
        if (BuildConfig.FLAVOR == "fcm") {
            assertFalse(requireNotNull(wake).exported)
            assertTrue(requireNotNull(metadata).getBoolean("firebase_messaging_installation_id_enabled"))
            assertFalse(metadata.getBoolean("firebase_messaging_auto_init_enabled", true))
            assertFalse(metadata.getBoolean("firebase_analytics_collection_enabled", true))
        } else {
            assertNull(wake)
            assertFalse(metadata?.containsKey("firebase_messaging_installation_id_enabled") == true)
            assertFalse(Push.available)
        }
    }

    @Test
    fun androidKeystoreAndLock() = runBlocking {
        val key = requireNotNull(phone.unlock(password, phone.newKit(), null, true))
        try {
            device.save(key)
            val wrapped = directory.resolve("unlock.v1")
            val frame = wrapped.readBytes()
            assertEquals(60, frame.size)
            assertFalse(frame.copyOfRange(12, 44).contentEquals(key))
            assertThrows(IllegalArgumentException::class.java) { device.save(ByteArray(31)) }
            val saved = requireNotNull(device.read())
            try {
                assertArrayEquals(key, saved)
                wrapped.appendBytes(byteArrayOf(0))
                assertNull(device.read())
                frame[frame.lastIndex] = (frame.last().toInt() xor 1).toByte()
                wrapped.writeBytes(frame)
                assertThrows(GeneralSecurityException::class.java) { device.read() }
                assertTrue(phone.sessionRemainingMs() in 1L..86_400_000L)
                phone.seal()
                assertEquals(0L, phone.sessionRemainingMs())
                try {
                    phone.restore(saved, true)
                    fail("Lock must invalidate previously enrolled keys")
                } catch (_: Fault.Locked) {
                    // The wrapper has been removed from the profile.
                }
            } finally {
                saved.fill(0)
            }
            device.erase()
            assertNull(device.read())
        } finally {
            key.fill(0)
        }
    }

    @Test
    fun boundedCursorHistory() {
        var pages = PagePath<Int>()
        for (i in 1..1030) pages = pages.advance(i)
        assertEquals(1031, pages.number)
        assertEquals(1024, pages.prior.size)
        assertEquals(1030, pages.back().number)
        assertEquals(PagePath<Int>(), PagePath<Int>().advance(null).back())
    }

    @Test
    fun concurrentEditAndHistory() = runBlocking {
        phone.unlock(password, phone.newKit(), null, false)
        val library = phone.library()
        val draft = phone.compose(library.work, "", query.date, query.zone, "13:00").copy(title = "Read offline", note = "Line one\n\n다음 📆")
        phone.save(draft)
        val generation = withTimeout(10_000) { phone.changed(library.generation) }
        assertTrue(generation > library.generation)
        val row = phone.agendaPage(query, 16u).rows.single()
        val filter = ParentFilter(library.work, "", "", row.identity.item, false, true, null)
        assertEquals(draft.title, phone.findParents(filter).rows.single().title)
        assertTrue(phone.findParents(filter.copy(excluding = row.identity.item)).rows.isEmpty())
        assertEquals(library.work, row.identity.archive)
        val pending = phone.compose(library.work, row.identity.item, query.date, query.zone, "13:00")
            .copy(title = "Read offline again")
        assertEquals(draft.note, pending.note)
        phone.keepDraft(pending)
        phone.patch(listOf(row.identity), EditBatch.ACTIVATE, "")
        val stale = phone.resumeDraft(library.work, pending.slot)
        try {
            phone.save(stale)
            fail("Stale draft was accepted")
        } catch (_: Fault.Conflict) {
            // Only an explicit merge can retry this save.
        }
        val review = phone.compareEdit(stale)
        assertFalse(review.overlap)
        assertEquals("Active", review.proposal.status)
        assertEquals(pending.title, review.proposal.title)
        phone.save(review.proposal)
        val revisions = phone.history(row.identity, null)
        assertTrue(revisions.size >= 3)
        val first = phone.historyPage(row.identity, null, 2u)
        assertEquals(revisions.take(2), first.rows)
        assertEquals(first.rows.last().cursor, first.next)
        val older = phone.historyPage(row.identity, first.next, 16u)
        assertEquals(revisions.drop(2), older.rows)
        assertNull(older.next)
        assertTrue(phone.drafts().isEmpty())
        val current = phone.agenda(query).rows.single()
        val closed = phone.patch(listOf(current.identity), EditBatch.COMPLETE, "")
        val done = phone.agenda(query)
        assertEquals("No open items", done.empty?.title)
        assertTrue(done.timeline.any { it.finished != null })
        phone.patch(closed, EditBatch.REOPEN, "")
        assertNull(phone.agenda(query).empty)
        phone.seal()
    }

    @Test
    fun multipleCheckInsShareOneDayAndUndoRestoresTheSchedule() = runBlocking {
        phone.unlock(password, phone.newKit(), null, false)
        val archive = phone.library().personal
        val future = LocalDate.now().plusDays(2)
        val initial = phone.compose(archive, "", future.toString(), "UTC", "08:00")
        val form = initial.copy(
            title = "Stretch after tea", kind = "Chore", preset = "Daily", enabled = true,
            fields = initial.fields + ("times" to "08:00,18:00")
        )
        phone.save(form)
        val focus = query.copy(date = future.toString(), zone = "UTC", archive = archive, only = form.identity.item)
        suspend fun week() = phone.insights(focus, 7u).chores.single()
        val day = focus.copy(date = future.plusDays(1).toString())
        val slots = phone.agenda(day).timeline.mapNotNull { it.slot }
        assertEquals(2, slots.size)
        val before = week()
        assertEquals(List(7) { ChoreMark.PLANNED }, before.marks)
        val first = phone.record(slots.first().token, CheckIn.DONE, 1u, null)
        val partial = week()
        assertEquals(ChoreMark.PARTIAL, partial.marks[1])
        assertEquals(0, partial.gaps.toInt())
        assertEquals(1, partial.checked.toInt())
        assertEquals(0, partial.returns.toInt())
        val second = phone.record(slots.last().token, CheckIn.DONE, 1u, null)
        assertEquals(ChoreMark.DONE, week().marks[1])
        assertEquals("Checked in", phone.agenda(day).empty?.title)
        phone.record(slots.last().token, CheckIn.UNDO, 1u, second)
        phone.record(slots.first().token, CheckIn.UNDO, 1u, first)
        assertEquals(before, week())
        assertEquals(2, phone.agenda(day).timeline.count { it.slot?.available == true })
        phone.seal()
    }

    @Test
    fun rollingReminderHandlesAndLocalMute() = runBlocking {
        phone.unlock(password, phone.newKit(), null, false)
        val future = LocalDate.now().plusDays(2).toString()
        val form = phone.compose(phone.library().personal, "", future, "UTC", "09:30").copy(
            title = "Water the orchids", kind = "Chore", preset = "Daily", enabled = true, privateText = true
        )
        assertTrue(phone.preview(form).isNotEmpty())
        phone.save(form)
        val queue = phone.horizon(4u)
        val handles = queue.alerts.map { it.handle }
        assertEquals(4, handles.toSet().size)
        assertTrue(queue.limited)
        assertTrue(queue.alerts.all { it.sensitive })
        assertEquals(3 * 86_400_000L, queue.alerts.last().fireMs - queue.alerts.first().fireMs)
        phone.acknowledge(handles, emptyList())
        assertEquals(handles, phone.horizon(4u).alerts.map { it.handle })
        phone.mute(form.identity, true)
        val muted = phone.horizon(4u)
        assertTrue(muted.alerts.isEmpty())
        assertEquals(handles.toSet(), muted.cancel.toSet())
        phone.acknowledge(emptyList(), muted.cancel)
        phone.mute(form.identity, false)
        val replacement = phone.horizon(4u)
        assertEquals(4, replacement.alerts.size)
        assertTrue(replacement.alerts.none { it.handle in handles })
        phone.seal()
    }

    @Test
    fun encryptedBackupAndRecovery() = runBlocking {
        val kit = phone.newKit()
        phone.unlock(password, kit, null, false)
        val draft = phone.compose(phone.library().personal, "", query.date, query.zone, "12:00")
            .copy(title = "Private backup sentinel")
        phone.save(draft)
        phone.seal()
        val archive = directory.resolve("portable.sillok")
        phone.backupFile(archive.path, password, kit)
        val next = Files.createDirectory(directory.toPath().resolve("new-device"))
        Mobile(next.toString()).use { replacement ->
            val fresh = replacement.newKit()
            try {
                replacement.verifyBackup(archive.path, fresh)
                fail("Wrong recovery key was accepted")
            } catch (_: Fault.Invalid) {
                // A valid kit for another vault must remain unusable.
            }
            replacement.verifyBackup(archive.path, kit)
            val changed = "replacement synthetic password"
            replacement.restoreBackup(archive.path, kit, changed, fresh)
            replacement.unlock(changed, null, null, false)
            assertEquals(draft.title, replacement.agenda(query).rows.single().title)
            replacement.seal()
        }
    }
}
