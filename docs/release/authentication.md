# Session Authentication

## Configuration and Lifetime

REST, GraphQL HTTP and SSE support typed API Key and OAuth configuration. New credentials are held only
in a bounded application session; saved requests and recovery drafts contain opaque
references and configuration. Restart, Clear credentials and Clear all invalidate
those references. Native exchange rotates them. This is not a credential vault.
Basic/Bearer fields retain their existing persistence behavior.

API Key supports header and query placement, environment/request templates, and
explicit replacement of matching manual fields. Query values use URL encoding.
OAuth tokens are scoped to an exact configured resource origin; a changed resolved
configuration cannot reuse an earlier token. REST and Collection Runner share the
same preparation path. Neither automatically starts authorization on Send.
Redirects are disabled for session authentication. Server echoes and user-authored
payloads remain inspectable; they are not automatically scrubbed of credentials.

OAuth Client Credentials uses the oauth2 SDK, an asynchronous reqwest client and
Rustman's rustls/Graviola provider. Token requests never follow redirects, use at
most 128 KiB of response data, and time out after 30 seconds. Secret/token fields
are capped at 16 KiB. HTTPS is required except numeric loopback HTTP. Client Basic
and form-body authentication are available. Certificate profiles are selected
independently for the token endpoint; workspace proxy use is explicit and fails
closed when unavailable. Insecure certificate flags are never accepted here.

Each desktop owns at most one pending OAuth operation. Cancel bypasses the normal
bounded command queue. Clearing credentials or closing the controller cancels the
operation. Generation checks discard stale completion. Acquisition failures never
reflect provider bodies or credentials in error messages. Token expiry blocks
Send/Runner until explicit authorization. Missing expiry is limited to one hour;
provided lifetimes are capped at 24 hours for this session.

The supported workflows do not implement a production identity server, Implicit
or Password grants, automatic background renewal, OIDC identity verification,
automatic endpoint discovery, or persistent encrypted credentials.

## Authorization Code + PKCE and Refresh

Select Authorization Code + PKCE in the native OAuth editor, enter an authorization
endpoint and token endpoint, and leave Client Secret empty for public clients.
Get Token explicitly opens the system browser. The provider must support native
loopback redirects with a dynamic port:
`http://127.0.0.1:<port>/oauth/callback`.

The oauth2 SDK generates the random state, verifier and S256 challenge. Rustman's
axum callback accepts only its expected Host, exact path and single matching state;
duplicate fields, invalid state and malformed grants are rejected. A valid denial
is terminal. The callback is one-shot, bounds fields and closes on completion,
cancel, timeout or a dropped workflow. Browser authorization is limited to two
minutes. The browser uses its own TLS/proxy configuration, not the token client's.

Refresh Token is enabled only when the current session has a refresh token. The
same exact resolved configuration is required. A returned replacement rotates the
stored refresh token; a successful response without a replacement retains it.
Starting refresh consumes the old session grant until successful completion. An
uncertain failure/cancellation requires fresh authorization, not automatic replay.
No refresh token is saved, exported, displayed or written to run reports.

## Local OAuth Development Fixture

Run explicitly from the repository:

```sh
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-simulator --example oauth_fixture -- 38445
```

This separate developer fixture is not automatically started or advertised as a
production identity provider. It binds only 127.0.0.1. Use port 0 for a free port;
Ctrl-C stops it. It is not yet an additional Local Services GUI protocol tab.

- Client Credentials: `rustman-cc` / `rustman-secret`, Basic or body authentication.
- PKCE public client: `rustman-desktop`, no Client Secret.
- Authorization URL: `http://127.0.0.1:38445/authorize` with explicit Allow/Deny.
- Token URL: `http://127.0.0.1:38445/token`.
- Resource origin: `http://127.0.0.1:38445`; resource path: `/resource`.
- API Key resource: `/api-key`, header `X-API-Key: rustman-key` or query
  `api_key=rustman-key`.

All identifiers/credentials above are public test data. Access tokens last 60
seconds, codes two minutes and refresh tokens one hour. Codes and refresh tokens
are one-use; refresh rotates its token. The fixture limits each live map to 128
records and request bodies to 16 KiB. It rejects wrong verifiers, code/refresh
replays and non-loopback redirects. This is not authentication for real users.

## GraphQL, SSE and Managed Local OAuth

See [shared HTTP security](shared-network-security.md) for the network Security dialogs, runtime credential guards and Local Services OAuth tab.
