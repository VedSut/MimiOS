package app.mimios.phone.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import app.mimios.phone.R
import app.mimios.phone.core.Run

/** Командная строка: сверху ответы, снизу поле. allowed — на компьютере команды разрешены */
@Composable
fun Commands(runs: List<Run>, online: Boolean, allowed: Boolean, busy: Boolean, why: String?, back: () -> Unit, stop: (Run) -> Unit, send: (String, () -> Unit) -> Unit) = Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
    var text by rememberSaveable { mutableStateOf("") }
    Row(Modifier.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Round(Icons.AutoMirrored.Rounded.ArrowBack, "Назад", click = back)
        Spacer(Modifier.width(14.dp))
        Column { T("Командная строка", 21.sp, X, lines = 1); T("cmd на компьютере, без прав администратора", 13.sp, M, pal.muted, lines = 1) }
    }
    if (!online || !allowed) {
        if (online) Says(R.drawable.mimi_work, "Команды выключены", "На компьютере открой окно «Mimi на телефоне» и включи «Команды с телефона».")
        else Says(R.drawable.mimi_oops, "Компьютер не на связи", "Команду можно отправить, когда он ответит.")
    }
    // последняя команда рядом с полем
    LazyColumn(Modifier.weight(1f).fillMaxWidth(), reverseLayout = true, verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.Bottom)) {
        items(runs.asReversed(), { it.ask }) { r ->
            Card(color = pal.voice) {
                Mono("> ${r.text}", true)
                if (r.out.isNotBlank()) SelectionContainer { Mono(r.out.trimEnd(), false) }
                T(when { !r.done -> "Выполняется…"; r.why.isNotEmpty() -> r.why; r.code == 0 -> "Готово"; else -> "Закончилась с кодом ${r.code}" }, 13.sp, S, pal.onVoice.copy(alpha = 0.75f), Modifier.padding(top = 8.dp))
                if (!r.done) { Spacer(Modifier.height(10.dp)); Button("Остановить", Modifier.fillMaxWidth(), Look.Soft) { stop(r) } }
            }
        }
    }
    if (!online || !allowed) return@Column
    why?.let { T(it, 14.sp, B, pal.danger, Modifier.padding(top = 10.dp, start = 6.dp)) }
    val style = TextStyle(color = pal.ink, fontSize = 15.sp, fontFamily = FontFamily.Monospace)
    // перенос строки команда не принимает: длинная просто занимает несколько строк на экране
    BasicTextField(text, { text = it.replace('\n', ' ').take(1000) }, Modifier.padding(top = 12.dp).fillMaxWidth().clip(Small).background(pal.card).padding(18.dp, 16.dp).semantics { contentDescription = "Команда" }, textStyle = style, maxLines = 5,
        cursorBrush = SolidColor(pal.accent), keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false)) { field ->
        Box { if (text.isEmpty()) T("Например, ipconfig", 15.sp, M, pal.muted); field() }
    }
    val ready = online && allowed && !busy && text.isNotBlank() && runs.none { !it.done }
    Button(if (busy) "Отправляю…" else "Выполнить", Modifier.padding(vertical = 12.dp).fillMaxWidth(), icon = Icons.Rounded.Fingerprint, on = ready) { send(text.trim()) { text = "" } }
}

@Composable
private fun Mono(t: String, head: Boolean) = BasicText(t, Modifier.padding(top = if (head) 0.dp else 8.dp), TextStyle(color = pal.onVoice, fontSize = if (head) 14.sp else 12.5.sp, fontWeight = if (head) B else M, fontFamily = FontFamily.Monospace, lineHeight = 1.35.em))
