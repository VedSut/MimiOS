package app.mimios.phone.core

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns

/** имя и размер; −1 — размер неизвестен */
fun about(c: Context, u: Uri): kotlin.Pair<String, Long> {
    var (name, size) = (u.lastPathSegment?.substringAfterLast('/') ?: "файл") to -1L
    runCatching {
        c.contentResolver.query(u, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use {
            if (it.moveToFirst()) { it.getString(0)?.let { n -> name = n }; if (!it.isNull(1)) size = it.getLong(1) }
        }
    }
    return name.take(200) to size
}

/** «Загрузки/Mimi» */
object Downloads {
    fun create(c: Context, name: String): Uri? = runCatching {
        // имя приходит с компьютера: путь из него убираем
        val n = name.replace(Regex("""[\\/:*?"<>|\p{Cntrl}]"""), "_").trim().trimStart('.').take(150).ifEmpty { "файл" }
        c.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, n)
            android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(n.substringAfterLast('.', "").lowercase())?.let { put(MediaStore.Downloads.MIME_TYPE, it) }
            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Mimi")
            put(MediaStore.Downloads.IS_PENDING, 1)
        })
    }.getOrNull()
    fun done(c: Context, u: Uri) { c.contentResolver.update(u, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null) }
}

fun size(b: Long): String = when {
    b < 0 -> "размер неизвестен"
    b < 1024 -> "$b Б"
    b < 1024 * 1024 -> "${b / 1024} КБ"
    b < 1024L * 1024 * 1024 -> dec(b / 1048576.0) + " МБ"
    else -> dec(b / 1073741824.0) + " ГБ"
}
fun dec(v: Double): String = String.format(java.util.Locale.ROOT, "%.1f", v).replace('.', ',')
