package app.mimios.phone

import android.content.Context
import android.content.Intent
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Bundle
import android.os.CancellationSignal
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.sp
import androidx.lifecycle.lifecycleScope
import app.mimios.phone.core.*
import app.mimios.phone.net.allowData
import app.mimios.phone.net.rawSign
import app.mimios.phone.net.unb64
import app.mimios.phone.ui.*
import kotlinx.coroutines.launch

/** Подпись после отпечатка, лица или PIN. fail(null) — человек передумал */
fun ComponentActivity.confirm(title: String, text: String, data: ByteArray, fail: (String?) -> Unit, done: (ByteArray) -> Unit) {
    val sg = (application as App).store.pc?.let { Vault.signature(it.alias) } ?: return fail("На телефоне не было блокировки экрана, или её сбросили. Поставь её и подключи компьютер заново")
    val p = BiometricPrompt.Builder(this).setTitle(title).setDescription(text)
        .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG or BiometricManager.Authenticators.DEVICE_CREDENTIAL).build()
    p.authenticate(BiometricPrompt.CryptoObject(sg), CancellationSignal(), mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(r: BiometricPrompt.AuthenticationResult) {
            val sig = runCatching { r.cryptoObject!!.signature!!.run { update(data); sign() } }.getOrNull()?.let(::rawSign)
            if (sig == null) fail("Телефон не выдал подпись. Попробуй ещё раз") else done(sig)
        }
        override fun onAuthenticationError(code: Int, text: CharSequence) = fail(if (code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED || code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED) null else text.toString())
    })
}

/** «Разрешить»: сначала показать, что именно, потом спросить отпечаток. Подпись выдаёт само хранилище Android, без разблокировки её не получить */
class AllowActivity : ComponentActivity() {
    private var why by mutableStateOf<String?>(null)
    private var busy by mutableStateOf(false)
    private var key by mutableStateOf("")
    private var verdict by mutableStateOf("")

    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        read(intent)
        setContent {
            Theme {
                val list by Pc.quests.collectAsState()
                // показываем и подписываем одни и те же слова: вопрос запомнен при открытии окна
                val alive = list.any { it.ask == key }
                val q = remember(key, alive) { list.find { it.ask == key } }
                val a = q?.acts?.find { it.v == verdict && it.sign }
                var open by remember { mutableStateOf(false) }
                LaunchedEffect(Unit) { open = true }
                BottomSheet(open, { open = false; finish() }) {
                    if (q == null || a == null) { T("Уже решено", 21.sp, X); T("На этот вопрос ответили, или он изменился.", 14.5.sp, M, pal.muted); Button("Понятно", Modifier.fillMaxWidth()) { finish() } }
                    else {
                        T(if (a.v == "allow") "Разрешить ${q.name}?" else "Отпустить ${q.name} без автозапуска?", 21.sp, X)
                        T(q.text, 15.sp, S)
                        if (q.exe.isNotEmpty()) T(q.exe, 13.sp, M, pal.muted)
                        T(if (a.v == "allow") "Программа продолжит работать, и Guard больше не остановит её." else "Программа продолжит работать, но сама запускаться не будет.", 14.sp, M, pal.muted)
                        why?.let { T(it, 14.sp, B, pal.danger) }
                        Button(if (busy) "Отправляю…" else "Подтвердить", Modifier.fillMaxWidth(), icon = Icons.Rounded.Fingerprint, on = !busy) { confirm(q, a) }
                        Button("Отмена", Modifier.fillMaxWidth(), Look.Soft) { open = false; finish() }
                    }
                }
            }
        }
    }
    override fun onNewIntent(i: Intent) { super.onNewIntent(i); read(i) }
    private fun read(i: Intent) { key = i.getStringExtra("ask") ?: ""; verdict = i.getStringExtra("v") ?: ""; why = null }

    private fun confirm(q: Quest, a: Act) {
        why = null
        val ask = unb64(q.ask) ?: return
        confirm(if (a.v == "allow") "Разрешить ${q.name}" else a.title, "Mimi Guard на компьютере", allowData(ask, a.v, q.face), { why = it }) { sig ->
            busy = true
            lifecycleScope.launch { decide(q, a, sig).onSuccess { finish() }.onFailure { why = it.message }; busy = false }
        }
    }

    companion object { fun intent(c: Context, q: Quest, a: Act): Intent = Intent(c, AllowActivity::class.java).setAction(q.ask + a.v).putExtra("ask", q.ask).putExtra("v", a.v).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) }
}
