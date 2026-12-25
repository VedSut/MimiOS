package app.mimios.phone.ui

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.*
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.mimios.phone.App
import app.mimios.phone.R
import app.mimios.phone.core.LinkService
import app.mimios.phone.net.Ticket
import app.mimios.phone.net.ticket
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import java.util.concurrent.Executors
import kotlinx.coroutines.launch

sealed interface Step { data object Hello : Step; data object Scan : Step; data class Check(val code: String?) : Step; data class Failed(val why: String) : Step }

/** Знакомство с компьютером. back — есть куда вернуться */
@Composable
fun Connect(first: Step = Step.Hello, back: (() -> Unit)? = null, done: () -> Unit) {
    val c = LocalContext.current
    val scope = rememberCoroutineScope()
    var step by remember { mutableStateOf(first) }
    var job by remember { mutableStateOf<kotlinx.coroutines.Job?>(null) }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> step = if (ok) Step.Scan else Step.Failed("Без камеры код не прочитать. Разреши её для Mimi в настройках телефона") }
    fun scan() { if (ContextCompat.checkSelfPermission(c, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) step = Step.Scan else camera.launch(Manifest.permission.CAMERA) }
    fun pair(t: Ticket) {
        step = Step.Check(null)
        job = scope.launch { LinkService.pair(c.applicationContext, (c.applicationContext as App).store, t) { step = Step.Check(it) }.onSuccess { done() }.onFailure { step = Step.Failed(it.message ?: "Не получилось") } }
    }
    BackHandler(step != Step.Hello || back != null) { job?.cancel(); if (step != Step.Hello) step = Step.Hello else back?.invoke() }
    AnimatedContent(step, transitionSpec = { (fadeIn(tween(260)) + scaleIn(tween(260), 0.97f)) togetherWith fadeOut(tween(140)) }, contentKey = { it::class }, label = "connect") { s ->
        if (s == Step.Scan) Scanner({ step = Step.Hello }) { pair(it) }
        else Column(Modifier.fillMaxSize().background(pal.back).safeDrawingPadding().verticalScroll(rememberScrollState()).padding(22.dp), Arrangement.spacedBy(14.dp), Alignment.CenterHorizontally) {
            when (s) {
                is Step.Check -> {
                    Spacer(Modifier.height(30.dp))
                    Mimi(R.drawable.mimi_work, 230.dp)
                    T(if (s.code == null) "Здороваюсь с компьютером" else "Сверь числа", 26.sp, X, align = TextAlign.Center)
                    if (s.code == null) Dots() else {
                        Card { T(s.code, 46.sp, X, modifier = Modifier.fillMaxWidth(), align = TextAlign.Center, digits = true) }
                        T("На компьютере должно быть такое же число. Если совпало, нажми там «Числа совпали, подключить».", 15.sp, M, pal.muted, align = TextAlign.Center)
                    }
                    Spacer(Modifier.height(6.dp))
                    Button("Отмена", Modifier.fillMaxWidth(), Look.Soft) { job?.cancel(); step = Step.Hello }
                }
                is Step.Failed -> {
                    Spacer(Modifier.height(30.dp))
                    Mimi(R.drawable.mimi_oops, 230.dp)
                    T("Не получилось", 26.sp, X)
                    T(s.why, 15.sp, M, pal.muted, align = TextAlign.Center)
                    Spacer(Modifier.height(6.dp))
                    Button("Попробовать ещё раз", Modifier.fillMaxWidth()) { scan() }
                }
                else -> {
                    if (back != null) Row(Modifier.fillMaxWidth()) { Round(Icons.AutoMirrored.Rounded.ArrowBack, "Назад", 46.dp, pal.card) { back() } }
                    Mimi(R.drawable.mimi_hello, 270.dp)
                    T("Привет! Я Mimi", 30.sp, X, align = TextAlign.Center)
                    T("Сделаю телефон пультом для компьютера. Дома работаю напрямую, а вне дома — если разрешишь.", 15.5.sp, M, pal.muted, align = TextAlign.Center)
                    Card {
                        How(1, "Открой на компьютере Mimi Care", "Вкладка «Телефон», кнопка «Подключить»")
                        How(2, "Включи связь и нажми «Показать код»", "Телефон и компьютер должны быть в одной сети")
                        How(3, "Наведи камеру на код", "Он действует две минуты")
                    }
                    Button("Подключить", Modifier.fillMaxWidth(), icon = Icons.Rounded.QrCodeScanner) { scan() }
                }
            }
        }
    }
}

@Composable
private fun How(n: Int, title: String, text: String) = Row(Modifier.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
    Box(Modifier.size(38.dp).clip(CircleShape).background(pal.tint), Alignment.Center) { T("$n", 16.sp, X, pal.accent) }
    Spacer(Modifier.width(14.dp))
    Column { T(title, 15.sp, B); T(text, 13.sp, M, pal.muted) }
}

@Composable
fun Dots() {
    val t = rememberInfiniteTransition(label = "dots")
    Row(Modifier.height(40.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        repeat(3) { i ->
            val y by t.animateFloat(0f, 1f, infiniteRepeatable(tween(420, i * 130, FastOutSlowInEasing), RepeatMode.Reverse), label = "dot")
            Box(Modifier.graphicsLayer { translationY = -y * 10.dp.toPx() }.size(11.dp).clip(CircleShape).background(pal.accent))
        }
    }
}

@Composable
private fun Scanner(back: () -> Unit, found: (Ticket) -> Unit) {
    val c = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val got by rememberUpdatedState(found)
    var wrong by remember { mutableStateOf(false) }
    val view = remember { PreviewView(c) }
    DisposableEffect(owner) {
        val worker = Executors.newSingleThreadExecutor()
        val main = ContextCompat.getMainExecutor(c)
        val reader = MultiFormatReader().apply { setHints(mapOf(DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE), DecodeHintType.TRY_HARDER to true)) }
        val f = ProcessCameraProvider.getInstance(c)
        var over = false
        f.addListener({
            if (over) return@addListener
            val p = runCatching { f.get() }.getOrNull() ?: return@addListener
            val look = ImageAnalysis.Builder().setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST).build()
            look.setAnalyzer(worker) { img -> val text = img.use { read(reader, it) }; if (text != null) main.execute { if (!over) { val t = ticket(text); if (t != null) { over = true; got(t) } else wrong = true } } }
            val show = Preview.Builder().build().apply { surfaceProvider = view.surfaceProvider }
            runCatching { p.unbindAll(); p.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, show, look) }
        }, main)
        onDispose { over = true; runCatching { if (f.isDone) f.get().unbindAll() }; worker.shutdown() }
    }
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        AndroidView({ view }, Modifier.fillMaxSize())
        Box(Modifier.align(Alignment.Center).size(250.dp).border(4.dp, Color.White, RoundedCornerShape(36.dp)))
        Box(Modifier.safeDrawingPadding().padding(16.dp)) { Round(Icons.AutoMirrored.Rounded.ArrowBack, "Назад", 50.dp, Color(0xCC201613), Color.White) { back() } }
        Column(Modifier.align(Alignment.BottomCenter).safeDrawingPadding().padding(18.dp).clip(Soft).background(Color(0xE6201613)).padding(20.dp)) {
            T(if (wrong) "Это другой код" else "Наведи на код на компьютере", 18.sp, X, Color.White)
            T(if (wrong) "Нужен тот, что в окне «Mimi на телефоне» после кнопки «Показать код»." else "Mimi Care, вкладка «Телефон», «Подключить», «Показать код».", 14.sp, M, Color(0xFFC4AAA0))
        }
    }
}

private fun read(r: MultiFormatReader, img: ImageProxy): String? {
    val y = img.planes[0]
    val b = ByteArray(y.buffer.remaining()).also { y.buffer.get(it) }
    val src = PlanarYUVLuminanceSource(b, y.rowStride, b.size / y.rowStride, 0, 0, minOf(img.width, y.rowStride), minOf(img.height, b.size / y.rowStride), false)
    return try { r.decodeWithState(BinaryBitmap(HybridBinarizer(src))).text } catch (_: com.google.zxing.ReaderException) { null } finally { r.reset() }
}
