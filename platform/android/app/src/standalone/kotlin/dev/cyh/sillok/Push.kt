package dev.cyh.sillok

/** Local reminders and foreground HTTP sync have no Firebase dependency in this variant. */
object Push {
    const val available = false
    fun initialize(app: Sillok) = Unit
    fun resume(app: Sillok) = Unit
    fun enabled(app: Sillok) = false
    suspend fun registerIfEnabled(app: Sillok) = Unit
    suspend fun change(app: Sillok, enabled: Boolean) = Unit
}
