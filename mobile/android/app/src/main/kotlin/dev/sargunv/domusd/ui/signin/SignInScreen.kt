@file:OptIn(ExperimentalMaterial3ExpressiveApi::class)

package dev.sargunv.domusd.ui.signin

import android.content.ActivityNotFoundException
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.KeyboardActionHandler
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.sargunv.domusd.R
import dev.sargunv.domusd.data.LocalNetwork
import dev.sargunv.domusd.ui.asString
import dev.sargunv.domusd.ui.designsystem.DomusdLayout
import dev.sargunv.domusd.ui.designsystem.DomusdShapes
import dev.sargunv.domusd.ui.designsystem.DomusdSpacing

@Composable
fun SignInScreen(viewModel: SignInViewModel) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  val context = LocalContext.current
  val localNetworkPermission =
    rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
      viewModel.onLocalNetworkResult(it)
    }

  LaunchedEffect(state.browserUrl) {
    val url = state.browserUrl ?: return@LaunchedEffect
    try {
      CustomTabsIntent.Builder().build().launchUrl(context, url.toUri())
      viewModel.onBrowserOpened()
    } catch (_: ActivityNotFoundException) {
      viewModel.onNoBrowser()
    }
  }
  LaunchedEffect(state.requestLocalNetwork) {
    if (state.requestLocalNetwork) {
      localNetworkPermission.launch(LocalNetwork.PERMISSION)
      viewModel.onLocalNetworkRequested()
    }
  }

  val working = state.busy || state.awaitingBrowser
  Box(
    modifier =
      Modifier.fillMaxSize()
        .safeDrawingPadding()
        .imePadding()
        .verticalScroll(rememberScrollState()),
    contentAlignment = Alignment.Center,
  ) {
    Column(
      modifier =
        Modifier.widthIn(max = DomusdLayout.maxAuthWidth)
          .fillMaxWidth()
          .padding(horizontal = DomusdSpacing.xxl, vertical = DomusdSpacing.xxl),
      horizontalAlignment = Alignment.CenterHorizontally,
    ) {
      Icon(
        painterResource(R.drawable.ic_home_filled),
        contentDescription = null,
        tint = MaterialTheme.colorScheme.primary,
        modifier = Modifier.size(56.dp),
      )
      Spacer(Modifier.height(DomusdSpacing.md))
      Text(
        stringResource(R.string.app_name),
        style = MaterialTheme.typography.headlineMedium,
        modifier = Modifier.semantics { heading() },
      )
      Text(
        stringResource(R.string.sign_in_tagline),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
      )
      Spacer(Modifier.height(DomusdSpacing.xxl))
      Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = DomusdShapes.sectionCard,
        modifier = Modifier.fillMaxWidth(),
      ) {
        Column(
          modifier = Modifier.padding(DomusdSpacing.xl),
          verticalArrangement = Arrangement.spacedBy(DomusdSpacing.md),
        ) {
          OutlinedTextField(
            state = viewModel.serverUrlField,
            modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.server_url)) },
            placeholder = { Text(stringResource(R.string.server_url_placeholder)) },
            lineLimits = TextFieldLineLimits.SingleLine,
            keyboardOptions =
              KeyboardOptions(
                keyboardType = KeyboardType.Uri,
                imeAction = ImeAction.Go,
                autoCorrectEnabled = false,
              ),
            onKeyboardAction = KeyboardActionHandler { viewModel.signIn() },
            enabled = !working,
          )
          state.error?.let { error ->
            Text(
              error.asString(),
              style = MaterialTheme.typography.bodyMedium,
              color = MaterialTheme.colorScheme.error,
              modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
          }
          Button(
            onClick = viewModel::signIn,
            enabled = !working && viewModel.serverUrlField.text.isNotBlank(),
            modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
          ) {
            if (working) {
              LoadingIndicator(Modifier.size(24.dp))
            } else {
              Text(stringResource(R.string.sign_in_with_sso))
            }
          }
          AnimatedVisibility(
            visible = state.awaitingBrowser,
            modifier = Modifier.align(Alignment.CenterHorizontally),
          ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
              Text(
                stringResource(R.string.sso_waiting),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
              )
              TextButton(onClick = viewModel::cancelSso) { Text(stringResource(R.string.cancel)) }
            }
          }
        }
      }
    }
  }
}
