package dev.sargunv.domusd.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

/** A signed-in server. [token] is null for servers that don't require sign-in. */
data class Session(val serverUrl: String, val token: String?)

private val Context.credentials: DataStore<Preferences> by preferencesDataStore("credentials")

/**
 * Persists the server URL and bearer token. The token is encrypted with a Keystore key before it
 * reaches DataStore; the server URL is kept after sign-out to prefill sign-in.
 */
class CredentialStore(context: Context, private val cipher: TokenCipher = TokenCipher()) {
  private val dataStore = context.applicationContext.credentials

  /** The current session, or null when signed out. */
  val session: Flow<Session?> =
    dataStore.data.map { prefs ->
      val url = prefs[SERVER_URL] ?: return@map null
      if (prefs[SIGNED_IN] != true) return@map null
      Session(serverUrl = url, token = prefs[TOKEN]?.let(cipher::decrypt))
    }

  val lastServerUrl: Flow<String?> = dataStore.data.map { it[SERVER_URL] }

  suspend fun save(session: Session) {
    val encrypted = session.token?.let(cipher::encrypt)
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
