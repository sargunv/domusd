package dev.sargunv.domusd.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.core.handlers.ReplaceFileCorruptionHandler
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import java.io.IOException
import kotlin.math.min
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.retryWhen
import kotlinx.coroutines.withContext

/** A signed-in server. [token] is null for servers that don't require sign-in. */
data class Session(val serverUrl: String, val token: String?)

private val Context.credentials: DataStore<Preferences> by
  preferencesDataStore(
    "credentials",
    // An unreadable file only costs a sign-in.
    corruptionHandler = ReplaceFileCorruptionHandler { emptyPreferences() },
  )

/**
 * Persists the server URL and bearer token. The token is encrypted with a Keystore key before it
 * reaches DataStore; the server URL is kept after sign-out to prefill sign-in.
 */
class CredentialStore(context: Context, private val cipher: TokenCipher = TokenCipher()) {
  private val dataStore = context.applicationContext.credentials

  /** A failed read (malformed files are replaced instead) is retried, so sign-in stays observed. */
  private val prefs: Flow<Preferences> =
    dataStore.data.retryWhen { cause, attempt ->
      if (cause !is IOException) return@retryWhen false
      delay(min(30_000L, 500L shl attempt.toInt().coerceAtMost(6)))
      true
    }

  /**
   * The current session, or null when signed out. A token that no longer decrypts (e.g. the
   * Keystore key was wiped) counts as signed out.
   */
  val session: Flow<Session?> =
    prefs
      .map { prefs ->
        val url = prefs[SERVER_URL] ?: return@map null
        if (prefs[SIGNED_IN] != true) return@map null
        val encrypted = prefs[TOKEN] ?: return@map Session(url, token = null)
        cipher.decrypt(encrypted)?.let { Session(url, it) }
      }
      .flowOn(Dispatchers.IO)

  val lastServerUrl: Flow<String?> = prefs.map { it[SERVER_URL] }

  suspend fun save(session: Session) {
    val encrypted = withContext(Dispatchers.IO) { session.token?.let(cipher::encrypt) }
    dataStore.edit { prefs ->
      prefs[SERVER_URL] = session.serverUrl
      prefs[SIGNED_IN] = true
      if (encrypted != null) prefs[TOKEN] = encrypted else prefs.remove(TOKEN)
    }
  }

  suspend fun signOut() {
    dataStore.edit { prefs ->
      prefs.remove(TOKEN)
      prefs.remove(SIGNED_IN)
    }
  }

  private companion object {
    val SERVER_URL = stringPreferencesKey("server_url")
    val TOKEN = stringPreferencesKey("token")
    val SIGNED_IN = booleanPreferencesKey("signed_in")
  }
}
