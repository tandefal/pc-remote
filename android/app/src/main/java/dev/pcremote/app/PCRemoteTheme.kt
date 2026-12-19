package dev.pcremote.app

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

internal val RemoteSuccess = Color(0xFF72E6AD)
internal enum class RemoteAccent(val id: String, val label: String, val color: Color) {
    MINT("mint", "Мята", Color(0xFF96F5CB)),
    SKY("sky", "Небо", Color(0xFF91D4FF)),
    LAVENDER("lavender", "Лаванда", Color(0xFFCAB6FF)),
    ROSE("rose", "Роза", Color(0xFFFFB8D3)),
    AMBER("amber", "Янтарь", Color(0xFFFFD18B)),
    SILVER("silver", "Серебро", Color(0xFFCFD9E5));

    companion object {
        fun fromId(id: String?) = entries.firstOrNull { it.id == id } ?: MINT
    }
}
private val RemoteColors = darkColorScheme(
    onPrimary = Color(0xFF0B191B),
    background = Color(0xFF0D171E), onBackground = Color(0xFFF4F6FB),
    surface = Color(0xFF18252D), onSurface = Color(0xFFF4F6FB),
    surfaceVariant = Color(0xFF213039), onSurfaceVariant = Color(0xFFB5C4CD),
    surfaceContainer = Color(0xFF18252D), surfaceContainerLow = Color(0xFF142028),
    surfaceContainerHigh = Color(0xFF213039), surfaceContainerHighest = Color(0xFF2F414B),
    outline = Color(0xFF8398A4), outlineVariant = Color(0xFF344651),
    error = Color(0xFFF38B9B), onError = Color(0xFF3C1020),
    errorContainer = Color(0xFF3A202D), onErrorContainer = Color(0xFFFFD9E0)
)

@Composable internal fun PCRemoteTheme(accent: RemoteAccent, content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = RemoteColors.copy(
            primary = accent.color,
            primaryContainer = lerp(RemoteColors.surface, accent.color, .24f),
            onPrimaryContainer = Color.White,
            secondary = accent.color,
            onSecondary = RemoteColors.onPrimary,
            secondaryContainer = lerp(RemoteColors.surface, accent.color, .15f),
            onSecondaryContainer = RemoteColors.onSurface
        ),
        shapes = Shapes(extraSmall = RoundedCornerShape(8.dp), small = RoundedCornerShape(10.dp),
            medium = RoundedCornerShape(14.dp), large = RoundedCornerShape(20.dp), extraLarge = RoundedCornerShape(28.dp)),
        typography = Typography(
            headlineMedium = TextStyle(fontSize = 30.sp, lineHeight = 36.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.6).sp),
            titleLarge = TextStyle(fontSize = 21.sp, lineHeight = 28.sp, fontWeight = FontWeight.SemiBold),
            titleMedium = TextStyle(fontSize = 16.sp, lineHeight = 24.sp, fontWeight = FontWeight.SemiBold),
            bodyLarge = TextStyle(fontSize = 16.sp, lineHeight = 24.sp),
            bodyMedium = TextStyle(fontSize = 14.sp, lineHeight = 21.sp),
            bodySmall = TextStyle(fontSize = 13.sp, lineHeight = 19.sp),
            labelLarge = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold)
        ), content = content
    )
}

@Composable internal fun RemoteCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Card(modifier, shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant), content = content)
}
