package dev.sargunv.domusd.ui.signin

import android.content.ActivityNotFoundException
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.animation.AnimatedContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.KeyboardActionHandler
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.sargunv.domusd.R
import dev.sargunv.domusd.data.LocalNetwork
import dev.sargunv.domusd.ui.asString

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
  LifecycleResumeEffect(viewModel) {
    viewModel.onResume()
    onPauseOrDispose {}
  }
  BackHandler(enabled = state.step == SignInUiState.Step.Credentials && !state.busy) {
    viewModel.changeServer()
  }

  Box(
    modifier = Modifier.fillMaxSize().safeDrawingPadding().verticalScroll(rememberScrollState()),
    contentAlignment = Alignment.Center,
  ) {
    Column(
      modifier = Modifier.widthIn(max = 480.dp).fillMaxWidth().padding(24.dp),
      verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
      Icon(
        painterResource(R.drawable.ic_home_filled),
        contentDescription = null,
        tint = MaterialTheme.colorScheme.primary,
        modifier = Modifier.size(48.dp),
      )
      Text(
        stringResource(R.string.sign_in_title),
        style = MaterialTheme.typography.headlineMedium,
        modifier = Modifier.semantics { heading() },
      )
      AnimatedContent(targetState = state.step, label = "sign-in step") { step ->
        when (step) {
          SignInUiState.Step.Server ->
            ServerStep(state, serverUrl = viewModel.serverUrlField, onConnect = viewModel::connect)
          SignInUiState.Step.Credentials ->
            CredentialsStep(
              state,
              apiKey = viewModel.apiKeyField,
              onChangeServer = viewModel::changeServer,
              onSignInWithSso = viewModel::signInWithSso,
              onSignInWithApiKey = viewModel::signInWithApiKey,
            )
        }
      }
    }
  }
}

@Composable
private fun ServerStep(state: SignInUiState, serverUrl: TextFieldState, onConnect: () -> Unit) {
  Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
    Text(
      stringResource(R.string.sign_in_body),
      style = MaterialTheme.typography.bodyLarge,
      color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    OutlinedTextField(
      state = serverUrl,
      modifier = Modifier.fillMaxWidth(),
      label = { Text(stringResource(R.string.server_url)) },
      placeholder = { Text(stringResource(R.string.server_url_placeholder)) },
      isError = state.error != null,
      supportingText = state.error?.let { { Text(it.asString()) } },
      lineLimits = TextFieldLineLimits.SingleLine,
      keyboardOptions =
        KeyboardOptions(
          keyboardType = KeyboardType.Uri,
          imeAction = ImeAction.Go,
          autoCorrectEnabled = false,
        ),
      onKeyboardAction = KeyboardActionHandler { onConnect() },
      enabled = !state.busy,
    )
    BusyButton(
      text = stringResource(R.string.action_continue),
      busy = state.busy,
      onClick = onConnect,
    )
  }
}

@Composable
private fun CredentialsStep(
  state: SignInUiState,
  apiKey: TextFieldState,
  onChangeServer: () -> Unit,
  onSignInWithSso: () -> Unit,
  onSignInWithApiKey: () -> Unit,
) {
  var showApiKey by rememberSaveable { mutableStateOf(!state.oidcEnabled) }
  Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
    Row(verticalAlignment = Alignment.CenterVertically) {
      Text(
        state.serverUrl,
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.weight(1f),
      )
      TextButton(onClick = onChangeServer, enabled = !state.busy) {
        Text(stringResource(R.string.change_server))
      }
    }
    if (state.oidcEnabled) {
      BusyButton(
        text = stringResource(R.string.sign_in_with_sso),
        busy = state.busy && !showApiKey,
        enabled = !state.busy,
        icon = R.drawable.ic_login,
        onClick = onSignInWithSso,
      )
      if (state.awaitingBrowser) {
        Text(
          stringResource(R.string.sso_waiting),
          style = MaterialTheme.typography.bodyMedium,
          color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
      }
      if (!showApiKey && state.error != null) {
        Text(state.error.asString(), color = MaterialTheme.colorScheme.error)
      }
      if (!showApiKey) {
        TextButton(
          onClick = { showApiKey = true },
          modifier = Modifier.align(Alignment.CenterHorizontally),
        ) {
          Text(stringResource(R.string.use_api_key))
        }
      }
    }
    if (showApiKey) {
      OutlinedSecureTextField(
        state = apiKey,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.api_key)) },
        isError = state.error != null,
        supportingText = {
          Text(state.error?.asString() ?: stringResource(R.string.api_key_supporting))
        },
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
        onKeyboardAction = KeyboardActionHandler { onSignInWithApiKey() },
        enabled = !state.busy,
      )
      if (state.oidcEnabled) {
        FilledTonalButton(
          onClick = onSignInWithApiKey,
          enabled = !state.busy,
          modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        ) {
          Text(stringResource(R.string.action_sign_in))
        }
      } else {
        BusyButton(
          text = stringResource(R.string.action_sign_in),
          busy = state.busy,
          icon = R.drawable.ic_key,
          onClick = onSignInWithApiKey,
        )
      }
    }
  }
}

@Composable
private fun BusyButton(
  text: String,
  busy: Boolean,
  onClick: () -> Unit,
  enabled: Boolean = !busy,
  icon: Int? = null,
) {
  Button(
    onClick = onClick,
    enabled = enabled,
    modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
  ) {
    if (busy) {
      CircularProgressIndicator(
        modifier = Modifier.size(ButtonDefaults.IconSize),
        strokeWidth = 2.dp,
      )
    } else if (icon != null) {
      Icon(
        painterResource(icon),
        contentDescription = null,
        modifier = Modifier.size(ButtonDefaults.IconSize),
      )
    }
    if (busy || icon != null) Spacer(Modifier.size(ButtonDefaults.IconSpacing))
    Text(text)
  }
}
