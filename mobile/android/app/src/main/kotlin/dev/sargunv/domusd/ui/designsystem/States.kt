@file:OptIn(ExperimentalMaterial3ExpressiveApi::class)

package dev.sargunv.domusd.ui.designsystem

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import dev.sargunv.domusd.R

/** Fills its space with the Expressive loading indicator. */
@Composable
fun LoadingState(modifier: Modifier = Modifier) {
  Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) { LoadingIndicator() }
}

/** An icon in a tonal circle over a title and description, with an optional action. */
@Composable
fun EmptyState(
  @DrawableRes icon: Int,
  title: String,
  modifier: Modifier = Modifier,
  description: String? = null,
  action: (@Composable () -> Unit)? = null,
) {
  Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
    Column(
      modifier =
        Modifier.widthIn(max = DomusdLayout.maxAuthWidth)
          .fillMaxWidth()
          .padding(horizontal = DomusdSpacing.xxl, vertical = 48.dp),
      horizontalAlignment = Alignment.CenterHorizontally,
      verticalArrangement = Arrangement.spacedBy(DomusdSpacing.md),
    ) {
      Box(
        Modifier.size(64.dp)
          .clip(CircleShape)
          .background(MaterialTheme.colorScheme.primaryContainer),
        contentAlignment = Alignment.Center,
      ) {
        Icon(
          painterResource(icon),
          contentDescription = null,
          tint = MaterialTheme.colorScheme.onPrimaryContainer,
          modifier = Modifier.size(30.dp),
        )
      }
      Text(title, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
      if (description != null) {
        Text(
          description,
          style = MaterialTheme.typography.bodyMedium,
          color = MaterialTheme.colorScheme.onSurfaceVariant,
          textAlign = TextAlign.Center,
        )
      }
      if (action != null) action()
    }
  }
}

/** Why something couldn't load, with a way to try again. */
@Composable
fun ErrorState(message: String, onRetry: () -> Unit, modifier: Modifier = Modifier) {
  EmptyState(
    icon = R.drawable.ic_cloud_off,
    title = stringResource(R.string.error_title),
    description = message,
    modifier = modifier,
    action = { FilledTonalButton(onClick = onRetry) { Text(stringResource(R.string.retry)) } },
  )
}
