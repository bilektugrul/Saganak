package dev.saganak.data

import androidx.sqlite.SQLiteConnection
import androidx.sqlite.SQLiteDriver
import androidx.sqlite.SQLiteStatement
import androidx.sqlite.execSQL

/**
 * Tek bağlantılı küçük SQLite sarmalayıcısı. Sürüm `PRAGMA user_version` ile tutulur (SQLiteOpenHelper ile aynı),
 * böylece Android'de daha önce oluşturulmuş veritabanları olduğu gibi açılır.
 */
open class SqlDatabase(
    driver: SQLiteDriver,
    path: String,
    private val version: Int,
) {
    private val lock = Any()
    private val conn: SQLiteConnection by lazy {
        driver.open(path).also { c ->
            c.prepare("PRAGMA journal_mode=WAL").use { it.step() }
            val current = c.prepare("PRAGMA user_version").use { if (it.step()) it.getLong(0).toInt() else 0 }
            if (current != version) {
                c.execSQL("BEGIN IMMEDIATE")
                try {
                    if (current == 0) onCreate(c) else onUpgrade(c, current, version)
                    c.execSQL("PRAGMA user_version = $version")
                    c.execSQL("COMMIT")
                } catch (e: Throwable) {
                    c.execSQL("ROLLBACK")
                    throw e
                }
            }
        }
    }

    protected open fun onCreate(db: SQLiteConnection) = Unit
    protected open fun onUpgrade(db: SQLiteConnection, oldVersion: Int, newVersion: Int) = Unit

    fun <T> use(block: (SQLiteConnection) -> T): T = synchronized(lock) { block(conn) }

    fun <T> transaction(block: (SQLiteConnection) -> T): T = synchronized(lock) {
        conn.execSQL("BEGIN IMMEDIATE")
        try {
            block(conn).also { conn.execSQL("COMMIT") }
        } catch (e: Throwable) {
            conn.execSQL("ROLLBACK")
            throw e
        }
    }
}

fun SQLiteStatement.bindAll(args: Array<out Any?>) {
    args.forEachIndexed { i, v ->
        val index = i + 1
        when (v) {
            null -> bindNull(index)
            is String -> bindText(index, v)
            is Long -> bindLong(index, v)
            is Int -> bindLong(index, v.toLong())
            is Boolean -> bindLong(index, if (v) 1 else 0)
            is Double -> bindDouble(index, v)
            is Float -> bindDouble(index, v.toDouble())
            else -> bindText(index, v.toString())
        }
    }
}

fun SQLiteConnection.exec(sql: String, vararg args: Any?) {
    prepare(sql).use { it.bindAll(args); it.step() }
}

fun <T> SQLiteConnection.query(sql: String, vararg args: Any?, row: (Row) -> T): List<T> =
    prepare(sql).use { st ->
        st.bindAll(args)
        val row0 = Row(st)
        buildList { while (st.step()) add(row(row0)) }
    }

fun SQLiteConnection.longOrNull(sql: String, vararg args: Any?): Long? =
    prepare(sql).use { st -> st.bindAll(args); if (st.step() && !st.isNull(0)) st.getLong(0) else null }

/** `INSERT INTO table (…) VALUES (…)`; eklenen satırın kimliği döner. */
fun SQLiteConnection.insert(table: String, values: Map<String, Any?>): Long {
    val cols = values.keys.joinToString(", ")
    val marks = values.keys.joinToString(", ") { "?" }
    exec("INSERT INTO $table ($cols) VALUES ($marks)", *values.values.toTypedArray())
    // Android sürücüsü SELECT'i başka bir bağlantıda çalıştırabilir; orada last_insert_rowid() 0 döner.
    // Yazmalar kilit altında sırayla yapıldığından en büyük satır numarası az önce eklenendir.
    return longOrNull("SELECT last_insert_rowid()")?.takeIf { it > 0 } ?: longOrNull("SELECT MAX(rowid) FROM $table") ?: -1
}

fun SQLiteConnection.update(table: String, values: Map<String, Any?>, where: String, vararg args: Any?) {
    val set = values.keys.joinToString(", ") { "$it = ?" }
    exec("UPDATE $table SET $set WHERE $where", *(values.values.toList() + args).toTypedArray())
}

/** Sütunlara adla erişim. */
class Row(private val st: SQLiteStatement) {
    private val index: Map<String, Int> by lazy { (0 until st.getColumnCount()).associateBy { st.getColumnName(it) } }

    private fun col(name: String) = index[name] ?: error("Sütun yok: $name")
    fun str(name: String): String? = col(name).let { if (st.isNull(it)) null else st.getText(it) }
    fun long(name: String): Long = st.getLong(col(name))
    fun longOrNull(name: String): Long? = col(name).let { if (st.isNull(it)) null else st.getLong(it) }
    fun int(name: String): Int = st.getLong(col(name)).toInt()
    fun str(i: Int): String = st.getText(i)
    fun long(i: Int): Long = st.getLong(i)
    fun isNull(i: Int): Boolean = st.isNull(i)
}
