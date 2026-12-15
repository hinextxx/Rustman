# Shared HTTP Security and Local OAuth

## GraphQL and SSE

Save/create a native request, then open **Security** beside the endpoint. Configure
an API Key or OAuth using the same gpui-component dialogs as REST. Get Token,
Refresh, Cancel and Clear remain explicit session actions. Selecting session
authentication overrides the older Basic/Bearer editor; Use manual auth restores
it. Saving persists metadata, never API key values, client secrets or tokens.

Resource TLS/proxy and OAuth token-endpoint TLS/proxy are independent. Resource
profiles must match the exact origin. System trust remains the default; explicit
private-CA and mTLS profiles use the existing bounded PEM preparation. Workspace
proxy opt-in requires the corresponding HTTP/HTTPS slot; direct mode ignores
system proxies. No insecure TLS flags or redirect forwarding are enabled here.
mTLS combined with a proxy is intentionally rejected.

GraphQL prepares URL, headers, authentication and transport again on every HTTP
query/mutation. Schema loading uses the prepared connection. An expired or cleared
token never silently triggers acquisition. GraphQL subscriptions now support the same scoped TLS/session authentication, with
independent initialization JSON. Proxies remain HTTP-only; see streaming-security.md.

SSE keeps reqwest-eventsource parsing, Last-Event-ID and retry policy. A runtime
generation/expiry guard is checked before each poll, including delayed reconnect.
Cleared, replaced or expired credentials stop idle streams and retries through
event-driven invalidation and captured expiry deadlines. Reconnect
explicitly to apply changed settings. Unsent preparation can be canceled; stale
preparation results cannot start an old request after switching requests.

Native collection exchange rotates credential IDs and marks imported TLS
references unavailable. Ordinary saved/recovery requests retain policy metadata;
restarting Rustman requires credentials to be entered again.

## Local Services: Network / OAuth

The managed service reuses the standalone OAuth fixture, axum, oauth2 PKCE and
Rustman's existing async-graphql/SSE fixtures. It binds only loopback, even if
external binding is selected. It is not a production identity provider.

- Default confidential client: `rustman-cc` / `rustman-secret`.
- Default public PKCE client: `rustman-desktop`; no client secret.
- Default API key: `rustman-key`, in `X-API-Key` or `api_key` query parameter.
- Access/code/refresh lifetimes default to 60/120/3600 seconds; bounds are
  1-3600, 1-300 and 1-86400 seconds respectively.
- Consent uses an official dropdown: Prompt, Allow or Deny. Prompt displays a
  local Allow/Deny page; deterministic modes support acceptance tests.
- Client IDs and test secrets are 1-128 unreserved ASCII characters. These fake
  service values are saved locally with the profile. Never enter production secrets.

Live endpoints offer Copy; resource, GraphQL and event-stream endpoints also offer
Use to load their matching client. Token and authorization endpoints are copied
into OAuth configuration, not sent as ordinary GET requests. Set the OAuth resource
origin to the displayed Base URL. `/graphql` supports real introspection, `hello`,
`counter` and `setCounter(value: Int!)`; `/sse/events` supports event count, interval
and Last-Event-ID. Both accept a fixture access token or the test API key.

Start/Stop use the managed service owner. Reset invalidates all fixture codes,
access tokens and refresh tokens without changing the listener address. Restart
also invalidates tokens. Codes and refresh tokens are single-use; expiry and
bounded token stores are enforced. Logs contain fixed route labels and status
codes, never credentials, query strings, request/response bodies or arbitrary paths.

External identity providers, enterprise proxies and real client certificates are
not certified by local fixtures. WebSocket/SSE/MQTT production infrastructure,
OIDC identity verification and automatic token refresh are outside the supported scope.
