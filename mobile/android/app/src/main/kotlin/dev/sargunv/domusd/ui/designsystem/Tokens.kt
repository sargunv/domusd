package dev.sargunv.domusd.ui.designsystem

import androidx.compose.animation.ContentTransform
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.unit.dp

/** The spacing scale every screen uses. */
object DomusdSpacing {
  val xs = 4.dp
  val sm = 8.dp
  val md = 12.dp
  val lg = 16.dp
  val xl = 20.dp
  val xxl = 24.dp
}

/** Corner shapes for cards and chat chrome. */
object DomusdShapes {
  val sectionCard = RoundedCornerShape(20.dp)
  val messageBubble = RoundedCornerShape(20.dp)
  val userBubble = RoundedCornerShape(20.dp, 20.dp, 6.dp, 20.dp)
  val composerField = RoundedCornerShape(28.dp)
}

/** Width limits so screens stay readable on foldables and tablets. */
object DomusdLayout {
  val maxContentWidth = 640.dp
  val maxConversationWidth = 720.dp
  val maxAuthWidth = 420.dp
}

/**
 * Navigation motion. Push, Back and predictive Back share one horizontal shared-axis geometry so
 * going forward and back feel paired; tabs fade through.
 */
object DomusdMotion {
  private const val NAV_MS = 260

  fun forward(): ContentTransform =
    ContentTransform(
      targetContentEnter =
        slideInHorizontally(tween(NAV_MS, easing = FastOutSlowInEasing)) { it / 4 } +
          fadeIn(tween(220)),
      initialContentExit =
        slideOutHorizontally(tween(NAV_MS, easing = FastOutSlowInEasing)) { -it / 8 } +
          fadeOut(tween(180)),
      targetContentZIndex = 1f,
    )

  fun pop(): ContentTransform =
    ContentTransform(
      targetContentEnter =
        slideInHorizontally(tween(NAV_MS, easing = FastOutSlowInEasing)) { -it / 8 } +
          fadeIn(tween(220)),
      initialContentExit =
        slideOutHorizontally(tween(NAV_MS, easing = FastOutSlowInEasing)) { it / 4 } +
          fadeOut(tween(220)),
      targetContentZIndex = -1f,
    )

  fun fadeThrough(): ContentTransform =
    (fadeIn(tween(210, delayMillis = 70)) + scaleIn(tween(210, delayMillis = 70), 0.96f))
      .togetherWith(fadeOut(tween(90)))
}
