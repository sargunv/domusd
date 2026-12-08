# domusd for iOS

A native SwiftUI client for domusd: sign in with SSO or an API key, control
lights and switches by room, and chat with the steward.

## Build

On a Mac with Xcode 26:

```sh
mise install
mise run build:ios   # api-gen, xcodegen generate, xcodebuild for the simulator
mise run test:ios    # api-gen, then DomusKit's tests on the host
```

To work in Xcode, run `mise run api-gen` and `xcodegen generate` in
`mobile/ios`, then open `Domusd.xcodeproj`. Xcode asks once to trust the
`OpenAPIGenerator` build plugin. `Domusd.xcodeproj` and `Domusd/Info.plist` are
generated from `project.yml` and are not checked in.

To try it against the demo home, run domusd with `--api-token`, create an API
key with `POST /api/v1/api-keys`, and sign in to `http://localhost:<port>` from
the simulator with that key.

## Layout

- `project.yml` — XcodeGen spec for the `Domusd` app target
  (`dev.sargunv.domusd`, iOS 26).
- `Domusd/` — The SwiftUI app: `App/` (entry point, account and Keychain
  session), `SignIn/`, `Home/`, `Steward/`, `Settings/`.
- `DomusKit/` — A Swift package with everything that isn't UI, so it builds and
  tests on macOS with `swift test`:
  - The typed API client, generated at build time by
    [swift-openapi-generator](https://github.com/apple/swift-openapi-generator)
    from `Sources/DomusKit/openapi.yaml`. `openapi-generator-config.yaml` lists
    the operations the app uses; add one there before calling it.
  - `KernelClient` wraps the generated `Client` with bearer auth and the
    kernel's error messages.
  - `LiveUpdates` follows `/api/v1/ws` and `AgentStreamEvent` decodes the
    steward's `/agent/sessions/{id}/stream` server-sent events.
  - `MobileSSO` and `PKCE` implement the mobile sign-in handshake.

## Where the client comes from

`mise run api-gen` emits `api/main.tsp` a second time, as OpenAPI 3.0, into
`DomusKit/Sources/DomusKit/openapi.yaml` (see `DomusKit/tspconfig.yaml`). The
generator can't use the project's 3.1 document as is:

- **Nullable fields disappear.** TypeSpec writes `T | null` as
  `anyOf: [T, {type: "null"}]` in 3.1. The generator skips the `null` branch
  ("Schema "null" is not supported", 92 warnings) and drops the whole property,
  so fields such as `AgentSessionDetail.last_error`, `active_run`, and
  `Lease.expires_at` are missing from the Swift types. In 3.0 TypeSpec writes
  `nullable: true`, which the generator reads as an optional.
- **Discriminated unions decode nothing.** TypeSpec emits `AgentMessagePart` as
  a `oneOf` of inline schemas with an empty discriminator `mapping`. The
  generator produces an enum with no cases that throws on every value, which
  would fail decoding any message. `typeOverrides` swaps in the hand-written
  `AgentMessagePart`. Naming the variants as models in TypeSpec would fix this
  at the source.

Two endpoints are hand-written until the contract declares them, each in one
file so it is easy to move onto the generated client later:

- `GET /api/v1/agent/sessions/{id}/stream` (`KernelClient.agentEvents`), sent
  through the same transport and decoded with the runtime's
  `asDecodedServerSentEventsWithJSONData`.
- `POST /api/v1/auth/oidc/mobile/exchange` (`MobileSSO.exchange`).
