package app.mimios.phone.ui

import android.graphics.BitmapFactory
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.mimios.phone.R
import app.mimios.phone.core.*
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** Открытые программы */
@Composable
fun Apps(list: List<PcApp>?, icons: Map<String, ImageBitmap>, pad: PaddingValues, close: (PcApp) -> Unit, stop: (PcApp) -> Unit) {
    var open by remember { mutableStateOf<String?>(null) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = pad, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (list == null) item { Box(Modifier.fillMaxWidth().height(200.dp), Alignment.Center) { Dots() } }
        else if (list.isEmpty()) item { Says(R.drawable.mimi_sit, "Всё закрыто", "На компьютере нет открытых программ.") }
        else items(list, { it.key }) { a ->
            Card(Modifier.animateItem(), pad = 14.dp) {
                Row(Modifier.press { open = if (open == a.key) null else a.key }.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(48.dp).clip(Small).background(pal.chip), Alignment.Center) { icons[a.key]?.let { Image(it, null, Modifier.size(32.dp)) } ?: Glyph(Icons.Rounded.Window, 22.dp, pal.muted) }
                    Spacer(Modifier.width(14.dp))
                    Column(Modifier.weight(1f)) { T(a.name, 16.sp, B, lines = 1); T(a.lock.ifEmpty { a.title }, 13.sp, M, pal.muted, lines = 1) }
                    Spacer(Modifier.width(10.dp))
                    Column(horizontalAlignment = Alignment.End) { if (a.mem > 0) { T("${a.cpu} %", 15.sp, X, if (a.cpu >= 50) pal.warn else pal.ink, digits = true); T(size(a.mem), 12.sp, M, pal.muted, digits = true) } }
                }
                AnimatedVisibility(open == a.key, enter = expandVertically() + fadeIn(), exit = shrinkVertically() + fadeOut()) {
                    if (a.lock.isNotEmpty()) T(if (a.lock.startsWith("Античит")) "Без античита игра закроется или заблокирует вход, поэтому с телефона его не остановить." else "Такие программы закрываются только на самом компьютере.", 13.5.sp, M, pal.muted, Modifier.padding(top = 12.dp))
                    else Row(Modifier.padding(top = 14.dp), Arrangement.spacedBy(10.dp)) {
                        Button(if (a.wins > 1) "Закрыть окна" else "Закрыть", Modifier.weight(1f), Look.Soft, Icons.Rounded.Close) { close(a) }
                        if (a.kill) Button("Остановить", Modifier.weight(1f), Look.Danger, Icons.Rounded.Block) { stop(a) }
                    }
                }
            }
        }
    }
}

/** Обмен: буфер и файлы */
@Composable
fun Share(files: List<PcFile>, moves: List<Move>, taken: String?, pad: PaddingValues, clipSend: () -> Unit, clipTake: () -> Unit, pick: () -> Unit, photos: () -> Unit, fetch: (PcFile) -> Unit, open: (Move) -> Unit) =
    LazyColumn(Modifier.fillMaxSize(), contentPadding = pad, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item("clip") {
            Card {
                Line("Буфер обмена", "Скопируй на одном устройстве, вставь на другом", Icons.Rounded.ContentPaste)
                Row(Modifier.padding(top = 10.dp), Arrangement.spacedBy(10.dp)) {
                    Button("На компьютер", Modifier.weight(1f), icon = Icons.Rounded.ArrowUpward, click = clipSend)
                    Button("С компьютера", Modifier.weight(1f), Look.Soft, Icons.Rounded.ArrowDownward, click = clipTake)
                }
                if (taken != null) Column(Modifier.padding(top = 12.dp).fillMaxWidth().clip(Small).background(pal.chip).padding(14.dp)) { T("Скопировано на телефон", 12.5.sp, M, pal.muted); T(taken, 14.sp, S, lines = 4) }
            }
        }
        item("send") {
            Card {
                Line("Отправить на компьютер", "Попадут в «Загрузки», в папку «С телефона»", Icons.AutoMirrored.Rounded.Send)
                Row(Modifier.padding(top = 10.dp), Arrangement.spacedBy(10.dp)) {
                    Button("Фото и видео", Modifier.weight(1f), Look.Soft, Icons.Rounded.Image, click = photos)
                    Button("Файлы", Modifier.weight(1f), Look.Soft, Icons.Rounded.Folder, click = pick)
                }
                T("Ещё можно нажать «Поделиться» в любой программе и выбрать Mimi.", 13.sp, M, pal.muted, Modifier.padding(top = 10.dp))
            }
        }
        if (moves.isNotEmpty()) {
            item("mh") { Head("Передача") }
            items(moves, { "m" + it.id }) { m ->
                Card(Modifier.animateItem(), pad = 16.dp) {
                    Line(m.name, when { m.error != null -> m.error; m.ready -> (if (m.way == Way.Up) "Отправлен, " else "Сохранён в «Загрузки/Mimi», ") + size(m.size.coerceAtLeast(0)); m.done > 0 -> "${size(m.done)} из ${size(m.size)}"; else -> "Готовлю" }, if (m.error != null) Icons.Rounded.ErrorOutline else if (m.ready) Icons.Rounded.Check else if (m.way == Way.Up) Icons.Rounded.ArrowUpward else Icons.Rounded.ArrowDownward) {
                        if (m.ready && m.uri != null) Button("Открыть", look = Look.Soft) { open(m) }
                    }
                    if (!m.ready && m.error == null) Bar(if (m.size > 0) m.done.toFloat() / m.size else 0f, modifier = Modifier.padding(top = 8.dp))
                }
            }
        }
        item("fh") { Head("Файлы с компьютера") }
        if (files.isEmpty()) item("fe") { Card { T("Пока пусто", 15.sp, S); T("На компьютере открой Mimi Care, вкладку «Телефон», и нажми «Отправить файл».", 13.5.sp, M, pal.muted) } }
        items(files, { "f" + it.id }) { f -> Card(Modifier.animateItem(), pad = 16.dp) { Line(f.name, size(f.size), Icons.AutoMirrored.Rounded.InsertDriveFile) { Round(Icons.Rounded.Download, "Скачать ${f.name}", 46.dp, pal.accent, pal.onAccent) { fetch(f) } } } }
    }

/** События: вопросы Guard и уведомления Mimi */
@Composable
fun Events(quests: List<Quest>, list: List<Event>, pad: PaddingValues, guard: (Quest, Act) -> Unit, clear: () -> Unit) = LazyColumn(Modifier.fillMaxSize(), contentPadding = pad, verticalArrangement = Arrangement.spacedBy(10.dp)) {
    items(quests, { "q" + it.ask }) { q -> QuestCard(q, Modifier.animateItem()) { guard(q, it) } }
    if (list.isEmpty() && quests.isEmpty()) item("none") { Says(R.drawable.mimi_sit, "Пока тихо", "Здесь появятся уведомления Mimi и вопросы Guard.") }
    if (list.isNotEmpty()) {
        item("card") { Card { list.forEachIndexed { i, e -> if (i > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(pal.line)); Line(e.title, e.body, if (e.guard) Icons.Rounded.Shield else Icons.Rounded.Notifications) { T(moment(e.at), 12.sp, M, pal.muted, digits = true) } } } }
        item("clear") { Button("Очистить", Modifier.fillMaxWidth(), Look.Soft, click = clear) }
    }
}
private fun moment(t: Long): String { val (d, n) = SimpleDateFormat("dd.MM", Locale.ROOT).let { it.format(Date(t)) to it.format(Date()) }; return if (d == n) SimpleDateFormat("HH:mm", Locale.ROOT).format(Date(t)) else d }

fun decode(p: ByteArray): ImageBitmap? = runCatching { BitmapFactory.decodeByteArray(p, 0, p.size)?.asImageBitmap() }.getOrNull()
