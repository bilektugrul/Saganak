package dev.saganak.desktop

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerButton
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.saganak.ui.onSecondaryClick
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalComposeUiApi::class, ExperimentalFoundationApi::class)
class RightClickTest {

    @Test fun rightClickActsLikeLongPressAndLeftClickStaysClick() {
        var secondary = 0
        var clicks = 0
        var longClicks = 0
        val scene = ImageComposeScene(200, 200, Density(1f)) {
            Box(
                Modifier.size(100.dp)
                    .onSecondaryClick { secondary++ }
                    .combinedClickable(onClick = { clicks++ }, onLongClick = { longClicks++ })
            )
        }
        scene.render()
        val at = Offset(50f, 50f)
        scene.sendPointerEvent(PointerEventType.Move, at)
        scene.sendPointerEvent(PointerEventType.Press, at, buttons = PointerButtons(isSecondaryPressed = true), button = PointerButton.Secondary)
        scene.sendPointerEvent(PointerEventType.Release, at, buttons = PointerButtons(), button = PointerButton.Secondary)
        scene.render(100_000_000L)
        assertEquals(1, secondary)
        assertEquals("a right click shouldn't count as a normal click", 0, clicks)

        scene.sendPointerEvent(PointerEventType.Press, at, buttons = PointerButtons(isPrimaryPressed = true), button = PointerButton.Primary)
        scene.sendPointerEvent(PointerEventType.Release, at, buttons = PointerButtons(), button = PointerButton.Primary)
        scene.render(200_000_000L)
        assertEquals(1, clicks)
        assertEquals(1, secondary)
        assertEquals(0, longClicks)
        scene.close()
    }
}
