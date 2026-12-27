package app.mimios.phone.ui

import android.graphics.BitmapFactory
import androidx.compose.animation.*
import androidx.compose.animation.core.tween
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
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.mimios.phone.R
import app.mimios.phone.core.*

enum class Power(val op: String, val title: String, val icon: ImageVector, val ask: String, val text: String) {
    Lock("lock", "Блокировка", Icons.Rounded.Lock, "", ""),
    Sleep("sleep", "Сон", Icons.Rounded.Bedtime, "Усыпить компьютер?", "Связь прервётся, пока он не проснётся. Разбудить его с телефона не получится."),
    Restart("restart", "Перезапуск", Icons.Rounded.RestartAlt, "Перезагрузить компьютер?", "Несохранённая работа в открытых программах пропадёт."),
    Off("off", "Выключить", Icons.Rounded.PowerSettingsNew, "Выключить компьютер?", "Несохранённая работа в открытых программах пропадёт. Включить его с телефона не получится."),
}

/** Пульт */
@Composable
fun Remote(s: PcState?, cover: kotlin.Pair<String, ByteArray>?, quests: List<Quest>, pad: PaddingValues, tell: (String, Array<kotlin.Pair<String, Any?>>) -> Unit, guard: (Quest, Act) -> Unit, cmd: () -> Unit = {}, power: (Power) -> Unit) {
    fun say(op: String, vararg f: kotlin.Pair<String, Any?>) = tell(op, arrayOf(*f))
    LazyColumn(Modifier.fillMaxSize(), contentPadding = pad, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        items(quests, { "q" + it.ask }) { QuestCard(it, Modifier.animateItem()) { a -> guard(it, a) } }
        if (s?.playing == true) item("game") {
            Row(Modifier.animateItem().fillMaxWidth().clip(Soft).background(pal.voice).padding(18.dp), verticalAlignment = Alignment.CenterVertically) {
                Glyph(Icons.Rounded.SportsEsports, 26.dp, pal.onVoice)
                Spacer(Modifier.width(14.dp))
                T(s.game.ifEmpty { "Идёт игра" }, 16.sp, B, pal.onVoice, Modifier.weight(1f), lines = 1)
                if (s.fps != null) T("${s.fps} FPS", 18.sp, X, pal.onVoice, digits = true)
            }
        }
        item("music") { Music(s?.song, cover) { say("media", "do" to it) } }
        item("volume") { Volume(s?.vol ?: 0, s?.mute == true, if (s?.mute == true) Icons.AutoMirrored.Rounded.VolumeOff else Icons.AutoMirrored.Rounded.VolumeUp, s?.vol != null, { say("mute", "on" to (s?.mute != true)) }) { say("vol", "v" to it) } }
        if (!s?.modes.isNullOrEmpty()) item("modes") {
            Card { for (m in s!!.modes) Line(m.name) { Switch(m.on, m.name) { say("mode", "id" to m.id, "on" to !m.on) } } }
        }
        item("load") {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Tile("Процессор", Icons.Rounded.Memory, pct(s?.cpu), "загружен", s?.cpu?.div(100f), Modifier.weight(1f))
                    Tile("Видеокарта", Icons.Rounded.DeveloperBoard, pct(s?.gpu), s?.temp?.let { "$it °C" } ?: "загружена", s?.gpu?.div(100f), Modifier.weight(1f))
                }
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    val mem = s?.takeIf { it.memAll > 0 }
                    Tile("Память", Icons.Rounded.Dns, mem?.let { dec(it.mem / 1073741824.0) + " ГБ" } ?: "–", mem?.let { "из ${dec(it.memAll / 1073741824.0)} ГБ" } ?: " ", mem?.let { it.mem.toFloat() / it.memAll }, Modifier.weight(1f))
                    Tile("Диск", Icons.Rounded.Storage, pct(s?.disk), s?.free?.let { "свободно ${size(it)}" } ?: "занят работой", s?.disk?.div(100f), Modifier.weight(1f))
                }
            }
        }
        if (s?.cmd != null) item("cmd") { Card(pad = 14.dp) { Line("Командная строка", if (s.cmd) "Выполнить команду на компьютере" else "Выключена на компьютере", Icons.Rounded.Terminal, cmd) { Glyph(Icons.AutoMirrored.Rounded.KeyboardArrowRight, 24.dp, pal.muted) } } }
        item("power") {
            Row(Modifier.fillMaxWidth().clip(Soft).background(pal.card).padding(vertical = 18.dp, horizontal = 8.dp)) {
                for (w in Power.entries) Column(Modifier.weight(1f), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
                    Round(w.icon, w.title, 54.dp, if (w == Power.Off) pal.tint else pal.chip, if (w == Power.Off) pal.accent else pal.ink) { power(w) }
                    T(w.title, 12.sp, S, pal.muted, lines = 1, align = TextAlign.Center)
                }
            }
        }
        if (s?.batt != null) item("batt") { T("Батарея ноутбука: ${s.batt} %" + if (s.charge) ", заряжается" else "", 13.5.sp, M, pal.muted, Modifier.fillMaxWidth(), align = TextAlign.Center) }
    }
}
private fun pct(v: Int?) = if (v == null) "–" else "$v %"

@Composable
private fun Music(song: Song?, cover: kotlin.Pair<String, ByteArray>?, cmd: (String) -> Unit) = Card {
    val art = remember(cover?.first, song?.key) { cover?.takeIf { it.first == song?.key }?.second?.let { runCatching { BitmapFactory.decodeByteArray(it, 0, it.size)?.asImageBitmap() }.getOrNull() } }
    Row(verticalAlignment = Alignment.CenterVertically) {
        AnimatedContent(art, transitionSpec = { fadeIn(tween(350)) togetherWith fadeOut(tween(350)) }, label = "cover") { a ->
            Box(Modifier.size(84.dp).clip(Small).background(pal.tint), Alignment.Center) { if (a != null) Image(a, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) else Glyph(Icons.Rounded.MusicNote, 34.dp, pal.accent) }
        }
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            T(song?.title ?: "Ничего не играет", 17.sp, X, lines = 2)
            T(song?.artist?.ifEmpty { "На компьютере" } ?: "Включи музыку или видео на компьютере", 13.5.sp, M, pal.muted, lines = 2)
        }
    }
    if (song != null) {
        Spacer(Modifier.height(14.dp))
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(20.dp, Alignment.CenterHorizontally), Alignment.CenterVertically) {
            Round(Icons.Rounded.SkipPrevious, "Назад", 52.dp, on = song.prev) { cmd("prev") }
            Round(if (song.on) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, if (song.on) "Пауза" else "Продолжить", 66.dp, pal.accent, pal.onAccent) { cmd("toggle") }
            Round(Icons.Rounded.SkipNext, "Дальше", 52.dp, on = song.next) { cmd("next") }
        }
    }
}

/** вопрос Guard с ответами */
@Composable
fun QuestCard(q: Quest, modifier: Modifier = Modifier, busy: Boolean = false, answer: (Act) -> Unit) = Card(modifier) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(46.dp).clip(Small).background(pal.danger), Alignment.Center) { Glyph(Icons.Rounded.Shield, 24.dp, pal.onDanger) }
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) { T(if (q.frozen) "Guard остановил программу" else "Guard спрашивает", 13.sp, M, pal.muted); T(q.name, 18.sp, X, lines = 2) }
    }
    Spacer(Modifier.height(10.dp))
    T(q.text, 15.sp, S)
    if (q.exe.isNotEmpty()) T(q.exe, 12.5.sp, M, pal.muted, Modifier.padding(top = 4.dp))
    if (q.frozen) T("Она заморожена и ждёт твоего ответа.", 13.sp, M, pal.muted, Modifier.padding(top = 4.dp))
    Spacer(Modifier.height(14.dp))
    q.acts.forEachIndexed { i, a -> Button(a.title, Modifier.fillMaxWidth().padding(bottom = if (i < q.acts.lastIndex) 8.dp else 0.dp), if (i == 0) Look.Main else Look.Soft, if (a.sign) Icons.Rounded.Fingerprint else null, !busy) { answer(a) } }
}
