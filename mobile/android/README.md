# domusd for Android

A native Android client for domusd: sign in to a server with its SSO, control
devices room by room, and chat with the steward.

## Build

```sh
mise run test:android        # from the repository root
```

That task compiles the TypeSpec contract (`mise run api-gen`), then runs
`./gradlew assembleDebug lint test` here. To build from Android Studio or plain
Gradle, run `mise run api-gen` once first: the client is generated from
`api/gen/openapi.yaml`, which is not checked in. Point Gradle at an Android SDK
with `ANDROID_HOME` or `local.properties` (`sdk.dir=…`).

To try it against a local server on an emulator, run domusd with the mock
identity provider and canned steward model from `mobile/dev/` (see `AGENTS.md`),
then forward both ports and sign in to `http://localhost:8080`:

```sh
adb reverse tcp:8080 tcp:8080
adb reverse tcp:9400 tcp:9400   # the mock identity provider, for the browser
```

## Releases

- **Nightly:** every push to `main` that touches the app or the API rebuilds the
  floating `nightly` prerelease (`.github/workflows/android-nightly.yml`).
- **Release:** pushing an `android-v1.2.3` tag publishes a GitHub release with
  `domusd-1.2.3.apk`, then rebuilds the F-Droid repo at
  <https://code.sargunv.dev/domusd/repo> from the newest three releases
  (`android-release.yml`, `android-fdroid.yml`). Obtainium can follow either.
- Version codes are the commit count, so every build upgrades the last.
- The release key and the F-Droid repo key live age-encrypted in `fnox.toml`.
  `mise run secrets:push` copies them to the repository's Actions secrets, and
  `mise run build:android:release` builds a signed APK locally.

## Layout

- `api/` — Kotlin/JVM module. The Fabrikt Gradle plugin generates
  kotlinx.serialization models and a Ktor client from the OpenAPI spec into
  `build/`. Nothing in it is hand-written.
- `app/` — The app: one activity, Jetpack Compose with Material 3 Expressive and
  dynamic color, Navigation 3 with an adaptive navigation suite (Home and
  Steward tabs, Settings pushed over them), ViewModels exposing `StateFlow`,
  manual dependency injection through `AppContainer`.
  - `data/` — `DomusdApi` wraps the generated clients for one session;
    `CredentialStore` keeps the bearer token in DataStore, encrypted with an
    Android Keystore AES-GCM key; `LiveUpdates` follows `/api/v1/ws`;
    `LocalNetwork` decides when Android 17's local network permission is needed.
  - `data/auth/` — PKCE and the redirect for mobile SSO (the exchange itself
    uses the generated client).
  - `data/agent/` — The steward's SSE stream, which the generated client can't
    follow, and the reducer that folds its events into message parts.

On Android 17 and later the app asks for the Nearby devices (local network)
permission before connecting to a server on the LAN. Emulator runs through
`adb reverse` reach it over loopback and never see the prompt.

## Why Fabrikt

openapi-generator 7.28.0 (`kotlin`, both `jvm-ktor` and `jvm-retrofit2`,
`kotlinx_serialization`) parses the spec but emits models that don't work:
untyped values become `@Contextual Map<String, Any?>`, which
kotlinx.serialization can't decode, and discriminated unions become a sealed
type with no subclasses (or, with `generateOneOfAnyOfWrappers`, a serializer
whose `when` has no branches). Fabrikt 29.3.0 maps untyped values to
`JsonElement`, enums to fault-tolerant enums, `utcDateTime` to
`kotlin.time.Instant`, and discriminated unions to sealed interfaces once each
variant is a named model in TypeSpec. Its Ktor client takes the base URL and
headers at runtime and returns a `NetworkResult` that `DomusdApi` unwraps into
exceptions.
