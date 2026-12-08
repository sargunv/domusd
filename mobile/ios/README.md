# domusd for iOS

A native SwiftUI client for domusd: sign in with SSO, control lights, switches
and settings by room, and chat with the steward.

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

To try it against the demo home, run the mock identity provider and the canned
steward model from `mobile/dev/`, then domusd with them (see `AGENTS.md`). The
mock provider serves plain HTTP, so also set `DOMUSD_SECURE_COOKIES=false`, or
WebKit drops the sign-in cookie. Sign in to `http://localhost:8080` from the
simulator.

## Layout

- `project.yml` — XcodeGen spec for the `Domusd` app target
  (`dev.sargunv.domusd`, iOS 26).
- `Domusd/` — The SwiftUI app: `App/` (entry point, account and Keychain
  session), `SignIn/`, `Home/`, `Steward/`, `Settings/`. Steward replies render
  as Markdown with [Textual](https://github.com/gonzalezreal/textual).
- `DomusKit/` — A Swift package with everything that isn't UI, so it builds and
  tests on macOS with `swift test`:
  - The typed API client, generated at build time by
    [swift-openapi-generator](https://github.com/apple/swift-openapi-generator)
    from `Sources/DomusKit/openapi.yaml`. `openapi-generator-config.yaml` lists
    the operations the app uses; add one there before calling it.
  - `KernelClient` wraps the generated `Client` with bearer auth and the
    kernel's error messages, and unwraps the runtime's `ClientError` so the app
    sees `CancellationError` and the system's own network errors.
  - `ServerAddress` reads a typed server address, assuming HTTPS unless the host
    is certainly local.
  - `LiveUpdates` follows `/api/v1/ws` and `AgentStreamEvent` decodes the
    steward's `/agent/sessions/{id}/stream` server-sent events.
  - `MobileSSO` and `PKCE` implement the mobile sign-in handshake.
  - `ChangeStatus` decides when a device counts as not responding, and
    `StreamingMarkdown` closes the spans a streaming reply stopped inside.

## Where the client comes from

`mise run api-gen` emits `api/main.tsp` a second time, as OpenAPI 3.0, into
`DomusKit/Sources/DomusKit/openapi.yaml` (see `DomusKit/tspconfig.yaml`). The
generator drops nullable fields from the project's 3.1 document: TypeSpec writes
`T | null` as `anyOf: [T, {type: "null"}]` in 3.1, the generator skips the
`null` branch and the whole property with it, so fields such as
`AgentSessionDetail.last_error` and `Lease.expires_at` would be missing. In 3.0
TypeSpec writes `nullable: true`, which the generator reads as an optional.

Every call the app makes, including the mobile SSO exchange and the steward's
event stream, goes through the generated client. The stream's frames are decoded
as the generated `AgentStreamEvent` with the runtime's
`asDecodedServerSentEventsWithJSONData`. Only the `/api/v1/ws` change feed is
hand-written, on `URLSessionWebSocketTask`.
