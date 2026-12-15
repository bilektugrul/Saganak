package dev.saganak.data

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The single source of truth for the download list in memory. Changes show up in [items] immediately and are
 * written to the database in order (on a single thread).
 */
@OptIn(ExperimentalCoroutinesApi::class)
class DownloadRepository(private val db: DownloadDb) {

    private val writer = Dispatchers.IO.limitedParallelism(1)
    private val scope = CoroutineScope(SupervisorJob() + writer)
    private val lock = Any()

    private val _items = MutableStateFlow(db.loadAll())
    val items: StateFlow<List<DownloadItem>> = _items.asStateFlow()

    fun get(id: Long): DownloadItem? = _items.value.firstOrNull { it.id == id }

    suspend fun insert(items: List<DownloadItem>): List<DownloadItem> = withContext(writer) {
        val saved = items.map { it.copy(id = db.insert(it)) }
        synchronized(lock) { _items.value = (saved.reversed() + _items.value) }
        saved
    }

    /** Transforms and saves the item. Returns null if the item doesn't exist. */
    fun update(id: Long, persist: Boolean = true, transform: (DownloadItem) -> DownloadItem): DownloadItem? {
        val updated: DownloadItem
        synchronized(lock) {
            val list = _items.value
            val index = list.indexOfFirst { it.id == id }
            if (index < 0) return null
            val old = list[index]
            updated = transform(old).copy(id = id)
            if (updated == old) return old
            _items.value = list.toMutableList().also { it[index] = updated }
        }
        if (persist) scope.launch { db.update(updated) }
        return updated
    }

    fun delete(ids: Collection<Long>) {
        val set = ids.toSet()
        synchronized(lock) { _items.value = _items.value.filterNot { it.id in set } }
        scope.launch { db.delete(set) }
    }
}
