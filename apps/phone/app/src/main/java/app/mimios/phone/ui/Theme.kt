package app.mimios.phone.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import app.mimios.phone.R

/** «Какао», те же цвета, что у MimiOS */
@Immutable
class Colors(val dark: Boolean, val back: Color, val card: Color, val chip: Color, val ink: Color, val muted: Color, val line: Color, val accent: Color, val onAccent: Color, val tint: Color, val danger: Color, val onDanger: Color, val ok: Color, val warn: Color, val voice: Color, val onVoice: Color)

private val Light = Colors(false, Color(0xFFF7F1F0), Color.White, Color(0xFFF3EBE9), Color(0xFF33211C), Color(0xFF7A6058), Color(0xFFF0E5E3), Color(0xFFCB4673), Color.White, Color(0xFFFBE9EF), Color(0xFFC43038), Color.White, Color(0xFF368A6E), Color(0xFFA9680F), Color(0xFF4A2F28), Color(0xFFFCF3EE))
private val Dark = Colors(true, Color(0xFF201613), Color(0xFF2D201C), Color(0xFF3B2A25), Color(0xFFFAEFEA), Color(0xFFC4AAA0), Color(0xFF42312B), Color(0xFFF484A5), Color(0xFF2E1118), Color(0xFF45272F), Color(0xFFEE6C6C), Color(0xFF330B0D), Color(0xFF70C4A2), Color(0xFFE8AC54), Color(0xFF46322C), Color(0xFFFAEFEA))

val LocalColors = staticCompositionLocalOf { Light }
val pal: Colors @Composable get() = LocalColors.current

@Composable fun Theme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) = CompositionLocalProvider(LocalColors provides if (dark) Dark else Light, content = content)

val Manrope = FontFamily(Font(R.font.manrope_medium, FontWeight.Medium), Font(R.font.manrope_semibold, FontWeight.SemiBold), Font(R.font.manrope_bold, FontWeight.Bold), Font(R.font.manrope_extrabold, FontWeight.ExtraBold))
val M = FontWeight.Medium
val S = FontWeight.SemiBold
val B = FontWeight.Bold
val X = FontWeight.ExtraBold

@Composable
fun T(text: String, size: TextUnit = 15.sp, weight: FontWeight = S, color: Color = pal.ink, modifier: Modifier = Modifier, lines: Int = Int.MAX_VALUE, align: TextAlign = TextAlign.Start, digits: Boolean = false) =
    BasicText(text, modifier, TextStyle(color = color, fontSize = size, fontWeight = weight, fontFamily = Manrope, lineHeight = 1.35.em, textAlign = align, fontFeatureSettings = if (digits) "tnum" else null), overflow = TextOverflow.Ellipsis, maxLines = lines)
