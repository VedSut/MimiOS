package app.mimios.phone.core

import app.mimios.phone.BuildConfig
import java.net.URL
import javax.net.ssl.HttpsURLConnection
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject

/** Новая версия приложения в последнем выпуске MimiOS. Скачивает её браузер, устанавливает человек */
object Updates {
    private const val HOME = "https://github.com/VedSut/MimiOS/releases/download/"

    private fun parts(v: String) = v.split('.').map { it.toIntOrNull() ?: 0 }
    fun newer(a: String, b: String): Boolean { val (x, y) = parts(a) to parts(b); for (i in 0 until maxOf(x.size, y.size)) { val d = x.getOrElse(i) { 0 } - y.getOrElse(i) { 0 }; if (d != 0) return d > 0 }; return false }

    /** версия и адрес файла из ответа GitHub */
    fun find(j: JsonObject): kotlin.Pair<String, String>? = j.list("assets").mapNotNull { a ->
        val v = Regex("""MimiPhone-(\d+(?:\.\d+){0,3})\.apk""").matchEntire(a.str("name"))?.groupValues?.get(1)
        val u = a.str("browser_download_url")
        if (v != null && u.startsWith(HOME)) v to u else null
    }.reduceOrNull { a, b -> if (newer(b.first, a.first)) b else a }

    /** null — новее ничего нет */
    suspend fun check(now: String = BuildConfig.VERSION_NAME): Result<kotlin.Pair<String, String>?> = withContext(Dispatchers.IO) {
        runCatching {
            val c = URL("https://api.github.com/repos/VedSut/MimiOS/releases/latest").openConnection() as HttpsURLConnection
            try {
                c.connectTimeout = 8000; c.readTimeout = 8000
                c.setRequestProperty("User-Agent", "MimiPhone")
                c.setRequestProperty("Accept", "application/vnd.github+json")
                if (c.responseCode == 404) return@runCatching null
                if (c.responseCode != 200) throw Told("GitHub не ответил")
                val b = c.inputStream.use { i -> val o = java.io.ByteArrayOutputStream(); val p = ByteArray(16384); while (o.size() < (2 shl 20)) { val n = i.read(p); if (n < 0) break; o.write(p, 0, n) }; o.toByteArray() }
                find(Json.parseToJsonElement(String(b)) as JsonObject)?.takeIf { newer(it.first, now) }
            } finally { c.disconnect() }
        }
    }
}
