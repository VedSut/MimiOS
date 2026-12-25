package app.mimios.phone.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.*
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import kotlin.math.roundToInt

val Soft = RoundedCornerShape(28.dp)
val Small = RoundedCornerShape(18.dp)

@Composable
fun Glyph(i: ImageVector, size: Dp = 22.dp, color: Color = pal.ink, name: String? = null) = Image(rememberVectorPainter(i), name, Modifier.size(size), colorFilter = ColorFilter.tint(color))

@Composable
fun Mimi(id: Int, height: Dp, modifier: Modifier = Modifier) =
    // худи у Mimi тёмное: на тёмном экране под ней светлая подложка
    if (pal.dark) Box(modifier.clip(RoundedCornerShape(36.dp)).background(Color(0xFFE6CDC6)).padding(horizontal = 34.dp, vertical = 14.dp)) { Image(painterResource(id), null, Modifier.height(height - 28.dp), contentScale = ContentScale.Fit) }
    else Image(painterResource(id), null, modifier.height(height), contentScale = ContentScale.Fit)

@Composable
fun Card(modifier: Modifier = Modifier, color: Color = pal.card, pad: Dp = 18.dp, content: @Composable ColumnScope.() -> Unit) =
    Column(modifier.fillMaxWidth().clip(Soft).background(color).animateContentSize(spring(stiffness = Spring.StiffnessMediumLow)).padding(pad), content = content)

/** нажатие: предмет чуть проседает и пружинит обратно */
fun Modifier.press(on: Boolean = true, role: Role = Role.Button, label: String? = null, click: () -> Unit): Modifier = composed {
    val src = remember { MutableInteractionSource() }
    val down by src.collectIsPressedAsState()
    val k by animateFloatAsState(if (down) 0.95f else 1f, spring(dampingRatio = 0.55f, stiffness = 700f), label = "press")
    val h = LocalHapticFeedback.current
    graphicsLayer { scaleX = k; scaleY = k }.clickable(src, null, on, label, role) { h.performHapticFeedback(HapticFeedbackType.ContextClick); click() }
}

enum class Look { Main, Soft, Danger }

@Composable
fun Button(text: String, modifier: Modifier = Modifier, look: Look = Look.Main, icon: ImageVector? = null, on: Boolean = true, click: () -> Unit) {
    val p = pal
    val (bg, fg) = when (look) { Look.Main -> p.accent to p.onAccent; Look.Soft -> p.chip to p.ink; Look.Danger -> p.danger to p.onDanger }
    Row(modifier.press(on, click = click).clip(Small).background(bg).graphicsLayer { alpha = if (on) 1f else 0.45f }.heightIn(min = 50.dp).padding(horizontal = 14.dp, vertical = 10.dp), Arrangement.Center, Alignment.CenterVertically) {
        if (icon != null) { Glyph(icon, 20.dp, fg); Spacer(Modifier.width(8.dp)) }
        T(text, 15.sp, B, fg, lines = 2, align = TextAlign.Center)
    }
}

@Composable
fun Round(icon: ImageVector, name: String, size: Dp = 48.dp, back: Color = pal.chip, tint: Color = pal.ink, on: Boolean = true, click: () -> Unit) =
    Box(Modifier.size(size).graphicsLayer { alpha = if (on) 1f else 0.35f }.press(on, label = name, click = click).clip(CircleShape).background(back), Alignment.Center) { Glyph(icon, size * 0.46f, tint, name) }

@Composable
fun Head(text: String, modifier: Modifier = Modifier) = T(text, 17.sp, X, modifier = modifier.padding(start = 6.dp, top = 10.dp, bottom = 2.dp).semantics { heading() })

/** строка настройки */
@Composable
fun Line(title: String, text: String = "", icon: ImageVector? = null, click: (() -> Unit)? = null, end: @Composable () -> Unit = {}) =
    Row((if (click != null) Modifier.press(click = click) else Modifier).fillMaxWidth().heightIn(min = 56.dp).padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) { Box(Modifier.size(42.dp).clip(CircleShape).background(pal.tint), Alignment.Center) { Glyph(icon, 21.dp, pal.accent) }; Spacer(Modifier.width(14.dp)) }
        Column(Modifier.weight(1f)) { T(title, 15.sp, S); if (text.isNotEmpty()) T(text, 13.sp, M, pal.muted) }
        Spacer(Modifier.width(10.dp))
        end()
    }

/** Громкость: широкая полоса, за которую удобно взяться не глядя */
@Composable
fun Volume(value: Int, muted: Boolean, icon: ImageVector, enabled: Boolean, onMute: () -> Unit, onSet: (Int) -> Unit) {
    val p = pal
    var drag by remember { mutableStateOf<Float?>(null) }
    // после отпускания показываем выбранное, пока компьютер не подтвердит
    var sent by remember { mutableStateOf<Int?>(null) }
    LaunchedEffect(value) { sent = null }
    val h = LocalHapticFeedback.current
    val set by rememberUpdatedState(onSet)
    val target = drag ?: ((sent ?: value) / 100f)
    val k by animateFloatAsState(target, if (drag != null) snap() else spring(stiffness = 500f), label = "volume")
    val fill by animateColorAsState(if (muted) p.line else p.tint, label = "fill")
    val shown = (target * 100).roundToInt()
    val now by rememberUpdatedState(target)
    Box(Modifier.fillMaxWidth().height(66.dp).clip(RoundedCornerShape(24.dp)).background(p.chip)
        .semantics { contentDescription = "Громкость"; progressBarRangeInfo = ProgressBarRangeInfo(shown.toFloat(), 0f..100f); setProgress { v -> set(v.roundToInt().coerceIn(0, 100)); true } }
        .pointerInput(enabled) {
            if (!enabled) return@pointerInput
            awaitEachGesture {
                val d = awaitFirstDown()
                var moved = 0f
                var last = 0L
                val start = now
                horizontalDrag(d.id) { c ->
                    moved += c.positionChange().x
                    if (abs(moved) > viewConfiguration.touchSlop || drag != null) {
                        c.consume()
                        val v = (start + moved / size.width).coerceIn(0f, 1f)
                        if ((v == 0f || v == 1f) && drag != v) h.performHapticFeedback(HapticFeedbackType.SegmentTick)
                        drag = v
                        if (c.uptimeMillis - last > 90) { last = c.uptimeMillis; set((v * 100).roundToInt()) }
                    }
                }
                drag?.let { sent = (it * 100).roundToInt(); set((it * 100).roundToInt()) }
                drag = null
            }
        }) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(k.coerceIn(0f, 1f)).background(fill))
        Row(Modifier.fillMaxSize().padding(start = 9.dp, end = 20.dp), verticalAlignment = Alignment.CenterVertically) {
            Round(icon, if (muted) "Включить звук" else "Выключить звук", 48.dp, if (muted) p.accent else p.card, if (muted) p.onAccent else p.accent, enabled, onMute)
            Spacer(Modifier.width(14.dp))
            T(if (muted) "Без звука" else "Громкость", 15.sp, S, modifier = Modifier.weight(1f))
            T("$shown", 20.sp, X, digits = true)
        }
    }
}

@Composable
fun Bar(k: Float, color: Color = pal.accent, modifier: Modifier = Modifier) {
    val v by animateFloatAsState(k.coerceIn(0f, 1f), spring(stiffness = 120f), label = "bar")
    Box(modifier.fillMaxWidth().height(7.dp).clip(CircleShape).background(pal.chip)) { Box(Modifier.fillMaxHeight().fillMaxWidth(v).clip(CircleShape).background(color)) }
}

@Composable
fun Tile(name: String, icon: ImageVector, value: String, note: String, k: Float?, modifier: Modifier = Modifier) = Column(modifier.clip(Soft).background(pal.card).padding(18.dp).semantics(true) {}) {
    Row(verticalAlignment = Alignment.CenterVertically) { Glyph(icon, 18.dp, pal.muted); Spacer(Modifier.width(8.dp)); T(name, 13.5.sp, S, pal.muted, lines = 1) }
    Spacer(Modifier.height(8.dp))
    T(value, 26.sp, X, digits = true, lines = 1)
    T(note, 12.5.sp, M, pal.muted, lines = 1)
    Spacer(Modifier.height(12.dp))
    // от 90 % — цвет предупреждения
    Bar(k ?: 0f, if ((k ?: 0f) >= 0.9f) pal.warn else pal.accent)
}

/** переключатель */
@Composable
fun Switch(on: Boolean, name: String, click: () -> Unit) {
    val x by animateFloatAsState(if (on) 1f else 0f, spring(dampingRatio = 0.7f, stiffness = 600f), label = "switch")
    val bg by animateColorAsState(if (on) pal.accent else pal.line, label = "switch")
    Box(Modifier.size(52.dp, 32.dp).clip(CircleShape).background(bg).semantics { contentDescription = name; toggleableState = androidx.compose.ui.state.ToggleableState(on) }.press(role = Role.Switch, click = click)) {
        Box(Modifier.padding(4.dp).size(24.dp).graphicsLayer { translationX = x * 20.dp.toPx() }.clip(CircleShape).background(if (pal.dark && on) pal.onAccent else Color.White))
    }
}

/** карточка снизу поверх экрана */
@Composable
fun BottomSheet(open: Boolean, close: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    val k by animateFloatAsState(if (open) 1f else 0f, if (open) spring(dampingRatio = 0.85f, stiffness = 380f) else tween(180), label = "sheet")
    if (k <= 0.001f && !open) return
    androidx.activity.compose.BackHandler(open) { close() }
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = k.coerceIn(0f, 1f) }.background(Color(0x66201613)).pointerInput(Unit) { detectTapGestures { close() } })
        Column(Modifier.align(Alignment.BottomCenter).graphicsLayer { translationY = (1f - k) * size.height }.padding(12.dp).navigationBarsPadding().imePadding().widthIn(max = 520.dp).fillMaxWidth().clip(RoundedCornerShape(32.dp)).background(pal.card)
            .pointerInput(Unit) { detectTapGestures {} }.verticalScroll(rememberScrollState()).padding(22.dp), Arrangement.spacedBy(12.dp), content = content)
    }
}

/** Mimi говорит: пустые и грустные места */
@Composable
fun Says(image: Int, title: String, text: String, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit = {}) = Column(modifier.fillMaxWidth().padding(vertical = 18.dp), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
    Mimi(image, 170.dp)
    Spacer(Modifier.height(4.dp))
    T(title, 19.sp, X, align = TextAlign.Center)
    T(text, 14.5.sp, M, pal.muted, Modifier.widthIn(max = 330.dp), align = TextAlign.Center)
    content()
}
