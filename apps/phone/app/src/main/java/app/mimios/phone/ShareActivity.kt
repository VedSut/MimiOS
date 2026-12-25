package app.mimios.phone

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.mimios.phone.core.*
import app.mimios.phone.ui.*
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/** «Поделиться» → Mimi: текст уходит в буфер обмена компьютера, файлы — в «Загрузки\С телефона» */
class ShareActivity : ComponentActivity() {
    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        val i = intent
        val files = when (i.action) {
            Intent.ACTION_SEND -> listOfNotNull(stream(i))
            Intent.ACTION_SEND_MULTIPLE -> @Suppress("DEPRECATION") i.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty().toList()
            else -> emptyList()
        // чужая программа может подсунуть ссылку на личный файл самой Mimi: берём только то, чем поделились другие
        }.filter { it.scheme == "content" && it.authority?.startsWith(packageName) != true }.take(100)
        val text = if (files.isEmpty()) i.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty() else ""
        val paired = (application as App).store.pc != null
        if (paired) LinkService.start(this)
        if (paired && b == null) LinkService.send(this, files)
        val before = Pc.moves.value.map { it.id }.toSet()
        setContent {
            Theme {
                var open by remember { mutableStateOf(false) }
                LaunchedEffect(Unit) { open = true }
                val moves by Pc.moves.collectAsState()
                var done by remember { mutableStateOf<String?>(null) }
                LaunchedEffect(Unit) {
                    if (paired && text.isNotEmpty()) {
                        if (Pc.status.value != Status.Online) withTimeoutOrNull(15_000) { Pc.status.first { it == Status.Online } }
                        done = Pc.ask("clip_set", "text" to text).fold({ "Готово: на компьютере нажми Ctrl+V" }, { it.message ?: "Не получилось" })
                    }
                }
                BottomSheet(open, { open = false; finish() }) {
                    val mine = moves.filter { it.id !in before && it.way == Way.Up }
                    when {
                        !paired -> { T("Компьютер ещё не подключён", 21.sp, X); T("Открой Mimi и подключи его по коду с экрана.", 14.5.sp, M, pal.muted); Button("Открыть Mimi", Modifier.fillMaxWidth()) { startActivity(Intent(this@ShareActivity, MainActivity::class.java)); finish() } }
                        text.isNotEmpty() -> { T("Текст на компьютер", 21.sp, X); T(text.take(300), 14.5.sp, M, pal.muted, lines = 4); val d = done; if (d == null) Dots() else T(d, 15.sp, B); Button("Закрыть", Modifier.fillMaxWidth(), Look.Soft) { finish() } }
                        files.isEmpty() -> { T("Этим поделиться не выйдет", 21.sp, X); T("Mimi передаёт текст, ссылки и файлы.", 14.5.sp, M, pal.muted); Button("Закрыть", Modifier.fillMaxWidth(), Look.Soft) { finish() } }
                        else -> {
                            T("На компьютер", 21.sp, X)
                            if (mine.isEmpty()) Dots()
                            for (m in mine.take(6)) { Line(m.name, m.error ?: if (m.ready) "Отправлен" else size(m.size), Icons.AutoMirrored.Rounded.InsertDriveFile); if (!m.ready && m.error == null) Bar(if (m.size > 0) m.done.toFloat() / m.size else 0f, modifier = Modifier.padding(bottom = 6.dp)) }
                            if (mine.size > 6) T("И ещё ${mine.size - 6}", 14.sp, M, pal.muted)
                            Button(if (mine.isNotEmpty() && mine.all { it.ready || it.error != null }) "Готово" else "Продолжить в фоне", Modifier.fillMaxWidth(), Look.Soft) { finish() }
                        }
                    }
                }
            }
        }
    }
    @Suppress("DEPRECATION") private fun stream(i: Intent): Uri? = i.getParcelableExtra(Intent.EXTRA_STREAM)
}
