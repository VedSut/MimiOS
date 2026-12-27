package app.mimios.phone

import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import app.mimios.phone.core.*
import app.mimios.phone.net.b64
import app.mimios.phone.net.cmdData
import app.mimios.phone.net.unb64
import app.mimios.phone.ui.*
import kotlinx.coroutines.launch

/** Команды компьютеру. Каждую подписывает хранилище Android после отпечатка, и подпись годится только для неё */
class CommandActivity : ComponentActivity() {
    private var why by mutableStateOf<String?>(null)
    private var busy by mutableStateOf(false)

    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        setContent {
            Theme {
                val runs by Pc.runs.collectAsState()
                val state by Pc.state.collectAsState()
                Box(Modifier.fillMaxSize().background(pal.back).systemBarsPadding().imePadding(), Alignment.TopCenter) {
                    Box(Modifier.widthIn(max = 620.dp)) {
                        Commands(runs, state != null, state?.cmd == true, busy, why, ::finish, { stop(it) }) { text, sent -> send(text, sent) }
                    }
                }
            }
        }
    }

    private fun send(text: String, sent: () -> Unit) {
        why = null
        busy = true
        lifecycleScope.launch {
            // число своё у каждой команды: перехваченная просьба второй раз не сработает
            val ask = Pc.ask("cmd_ask").getOrElse { why = it.message; busy = false; return@launch }.str("ask")
            val raw = unb64(ask)
            if (raw?.size != 32) { why = "Компьютер ответил непонятно"; busy = false; return@launch }
            confirm("Выполнить на компьютере", text, cmdData(raw, text), { why = it; busy = false }) { sig ->
                lifecycleScope.launch {
                    Pc.runs.value = (Pc.runs.value + Run(ask, text)).takeLast(20)
                    Pc.ask("cmd", "ask" to ask, "text" to text, "sig" to b64(sig)).onSuccess { sent() }.onFailure { e -> why = e.message; Pc.runs.value = Pc.runs.value.filter { it.ask != ask } }
                    busy = false
                }
            }
        }
    }
    private fun stop(r: Run) { lifecycleScope.launch { Pc.ask("cmd_stop", "ask" to r.ask).onFailure { why = it.message } } }

    companion object { fun intent(c: Context): Intent = Intent(c, CommandActivity::class.java) }
}
