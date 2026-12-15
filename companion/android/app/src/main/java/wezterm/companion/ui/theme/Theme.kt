package wezterm.companion.ui.theme

import android.graphics.Paint
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import wezterm.companion.R

private val LightColors = lightColorScheme(
    primary = Color(0xFF3D5AFE),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFDDE1FF),
    onPrimaryContainer = Color(0xFF001257),
    secondary = Color(0xFF5B5D72),
    tertiary = Color(0xFF8A5100),
    tertiaryContainer = Color(0xFFFFDCBE),
    onTertiaryContainer = Color(0xFF2C1600),
    background = Color(0xFFF8F9FC),
    surface = Color(0xFFF8F9FC),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFFB9C3FF),
    onPrimary = Color(0xFF00218B),
    primaryContainer = Color(0xFF1F3AC4),
    onPrimaryContainer = Color(0xFFDDE1FF),
    secondary = Color(0xFFC4C5DD),
    tertiary = Color(0xFFFFB870),
    tertiaryContainer = Color(0xFF693C00),
    onTertiaryContainer = Color(0xFFFFDCBE),
    background = Color(0xFF111318),
    surface = Color(0xFF111318),
)

/** Colors for rendering terminal content; always dark, like a terminal. */
@Immutable
data class TerminalColors(
    val background: Color = Color(0xFF16171F),
    val foreground: Color = Color(0xFFD5D9EE),
    val dim: Color = Color(0xFF7E849E),
    val cursor: Color = Color(0xFF7AA2F7),
    val border: Color = Color(0xFF2A2C3A),
)

/** Status colors that work on both light and dark surfaces */
@Immutable
data class StatusColors(
    val busy: Color,
    val quiet: Color,
    val attention: Color,
    val error: Color,
)

val LocalTerminalColors = staticCompositionLocalOf { TerminalColors() }
val LocalStatusColors = staticCompositionLocalOf {
    StatusColors(Color(0xFF2E9E5B), Color(0xFF8E90A6), Color(0xFFE08A00), Color(0xFFD93A3A))
}

/**
 * JetBrains Mono, the font WezTerm ships. Unlike the system monospace
 * font it has box drawing and block characters at the same width as
 * letters, so tables and borders drawn by terminal programs line up.
 */
val TerminalFont = FontFamily(
    Font(R.font.jetbrains_mono_regular, FontWeight.Normal),
    Font(R.font.jetbrains_mono_bold, FontWeight.Bold),
)

/**
 * Symbols that terminal programs use but that some phones have no font
 * for, with look-alikes that [TerminalFont] has. Claude Code, for one,
 * draws its mode indicator with ⏵⏵.
 */
private val lookAlikes = mapOf(
    '⏴' to '◂', '⏵' to '▸', '⏶' to '▴', '⏷' to '▾',
    '⏸' to '‖', '⏹' to '■', '⏺' to '●',
)

/** The [lookAlikes] for the symbols that this phone can't draw */
private val substitutes: Map<Char, Char> by lazy {
    val paint = Paint()
    lookAlikes.filterKeys { !paint.hasGlyph(it.toString()) }
}

/** Terminal text with symbols this phone can't draw replaced by look-alikes */
fun String.forTerminalDisplay(): String =
    if (none { it in substitutes }) this else String(CharArray(length) { substitutes[this[it]] ?: this[it] })

@Composable
fun CompanionTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val context = LocalContext.current
    val colors = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        dark -> DarkColors
        else -> LightColors
    }
    val status = if (dark) {
        StatusColors(Color(0xFF5BD68A), Color(0xFF8E90A6), Color(0xFFFFB454), Color(0xFFFF8A80))
    } else {
        StatusColors(Color(0xFF2E9E5B), Color(0xFF8E90A6), Color(0xFFE08A00), Color(0xFFD93A3A))
    }
    androidx.compose.runtime.CompositionLocalProvider(LocalStatusColors provides status) {
        MaterialTheme(colorScheme = colors, content = content)
    }
}
