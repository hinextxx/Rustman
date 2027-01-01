# Credential Persistence Policy

## Field inventory

| Input | Persistence and restart behavior |
| --- | --- |
| REST/WebSocket Basic and Bearer | Literal request input is plaintext in saved definitions and recovery drafts |
| GraphQL legacy Basic/Bearer/API Key and SSE Basic/Bearer | Known literal values are plaintext request input; an unavailable value remains unavailable until explicitly replaced |
| Socket.IO namespace token/JSON and MQTT password | Literal request input is plaintext; these are not the session HTTP handshake credential store |
| Session API Key/OAuth, including shared network Security | Only configuration and credential IDs are saved; key values, client secrets and tokens remain in the application session and must be supplied after restart |
| Redis ACL | Username and password belong to a session and an exact TLS origin. The request saves a local reference. Collection exports and portable backups invalidate this reference. Re-enter credentials after restarting. |
| Environment/request variables, manual headers, gRPC metadata, bodies and scripts | User-authored content may contain plaintext secrets; template substitution is not a vault |
| Request history | Archived request definitions may retain literal secrets; clearing session credentials does not erase history |
| Local Services test credentials | Plaintext fixture configuration; never use production credentials |
| TLS profiles | Persist file references and scope, not certificate/private-key file contents; reopening a reference does not copy a private key into the database |
| HTTP cookies and retained traffic | Runtime state; responses or copied/exported traffic can still echo secrets |

GUI session projection omits some duplicate credential fields. That omission does
not erase the authoritative saved request or recovery draft. Imported portable
requests can have unavailable/removed typed authorization; not all protocols use
the same empty-versus-unavailable representation.

## Clearing and sharing

Clearing a session credential invalidates its guards, including run-owned child
guards. Unrelated credential IDs and independent application sessions remain
usable. Clear-all affects the current authentication session, not literal request
fields, environments, fixture configuration or previously exported files.

Native collection and workspace portable exports remove supported typed secret
fields and variable values, but do not scan arbitrary user content. Plaintext
workspace archives and credential-inclusive collection exports can preserve saved
secrets. Neither includes values that exist only in the authentication session.
Generated request code and raw response/traffic exports are different features:
they may contain effective request values or server-echoed secrets and must be
reviewed before sharing. Safe diagnostic errors and Runner summaries are not raw
traffic exporters.
