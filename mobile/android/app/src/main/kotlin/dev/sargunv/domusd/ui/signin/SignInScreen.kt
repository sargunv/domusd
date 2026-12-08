package dev.sargunv.domusd.ui.signin

import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.animation.AnimatedContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import dev.sargunv.domusd.R

@Composable
fun SignInScreen(viewModel: SignInViewModel = viewModel(factory = SignInViewModel.Factory)) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  val context = LocalContext.current

  LaunchedEffect(state.browserUrl) {
    val url = state.browserUrl ?: return@LaunchedEffect
    CustomTabsIntent.Builder().build().launchUrl(context, url.toUri())
    viewModel.onBrowserOpened()
  }

  Box(
    modifier =
      Modifier.fillMaxSize()
        .safeDrawingPadding()
        .imePadding()
        .verticalScroll(rememberScrollState()),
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
      Text(stringResource(R.string.sign_in_title), style = MaterialTheme.typography.headlineMedium)
      AnimatedContent(targetState = state.step, label = "sign-in step") { step ->
        when (step) {
          SignInUiState.Step.Server -> ServerStep(viewModel, state)
          SignInUiState.Step.Credentials -> CredentialsStep(viewModel, state)
        }
      }
    }
  }
}

@Composable
private fun ServerStep(viewModel: SignInViewModel, state: SignInUiState) {
  Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
    Text(
      stringResource(R.string.sign_in_body),
      style = MaterialTheme.typography.bodyLarge,
      color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    OutlinedTextField(
      state = viewModel.serverUrlField,
      modifier = Modifier.fillMaxWidth(),
      label = { Text(stringResource(R.string.server_url)) },
      placeholder = { Text(stringResource(R.string.server_url_placeholder)) },
      isError = state.error != null,
      supportingText = state.error?.let { { Text(it) } },
      lineLimits = TextFieldLineLimits.SingleLine,
      keyboardOptions =
        KeyboardOptions(
          keyboardType = KeyboardType.Uri,
          imeAction = ImeAction.Go,
          autoCorrectEnabled = false,
        ),
      onKeyboardAction = KeyboardActionHandler { viewModel.connect() },
      enabled = !state.busy,
    )
    BusyButton(
      text = stringResource(R.string.action_continue),
      busy = state.busy,
      onClick = viewModel::connect,
    )
  }
}

@Composable
private fun CredentialsStep(viewModel: SignInViewModel, state: SignInUiState) {
  var showApiKey by rememberSaveable { mutableStateOf(!state.oidcEnabled) }
  Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
    Row(verticalAlignment = Alignment.CenterVertically) {
      Text(
        state.serverUrl,
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.weight(1f),
      )
      TextButton(onClick = viewModel::changeServer, enabled = !state.busy) {
        Text(stringResource(R.string.change_server))
      }
    }
    if (state.oidcEnabled) {
      BusyButton(
        text = stringResource(R.string.sign_in_with_sso),
        busy = state.busy && !showApiKey,
        icon = R.drawable.ic_login,
        onClick = viewModel::signInWithSso,
      )
      if (state.awaitingBrowser) {
        Text(
          stringResource(R.string.sso_waiting),
          style = MaterialTheme.typography.bodyMedium,
          color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
      }
      if (!showApiKey && state.error != null) {
        Text(state.error, color = MaterialTheme.colorScheme.error)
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
        state = viewModel.apiKeyField,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.api_key)) },
        isError = state.error != null,
        supportingText = { Text(state.error ?: stringResource(R.string.api_key_supporting)) },
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
        onKeyboardAction = KeyboardActionHandler { viewModel.signInWithApiKey() },
        enabled = !state.busy,
      )
      if (state.oidcEnabled) {
        FilledTonalButton(
          onClick = viewModel::signInWithApiKey,
          enabled = !state.busy,
          modifier = Modifier.fillMaxWidth(),
        ) {
          Text(stringResource(R.string.action_sign_in))
        }
      } else {
        BusyButton(
          text = stringResource(R.string.action_sign_in),
          busy = state.busy,
          icon = R.drawable.ic_key,
          onClick = viewModel::signInWithApiKey,
        )
      }
    }
  }
}

@Composable
private fun BusyButton(text: String, busy: Boolean, onClick: () -> Unit, icon: Int? = null) {
  Button(onClick = onClick, enabled = !busy, modifier = Modifier.fillMaxWidth().height(48.dp)) {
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
