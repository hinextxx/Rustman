# HTTPS Trust and Client Certificates v1

## Ownership

Workspace profiles and request references belong to rustman-domain. The application
validates profile policy and resolves bounded artifact files. REST and Collection
Runner capture options through the same helper and execute through HttpAdapter.
The GUI only edits typed metadata and submits intents.

The HTTP adapter uses reqwest 0.12.23, rustls 0.23.36 and the existing Graviola
provider. Local HTTPS uses axum-server 0.8.0 with tls-rustls-no-provider and the same
provider, not a handwritten HTTP/TLS loop or a foreign crypto binding. See the
[axum-server configuration API](https://docs.rs/axum-server/0.8.0/axum_server/tls_rustls/struct.RustlsConfig.html).

## Profile Workflow

1. Open Settings > TLS Certificates > Add TLS profile.
2. Give the profile a name and exact origin, such as https://localhost:8443.
3. Choose a private CA PEM bundle and/or a client PEM certificate chain plus its
   unencrypted PKCS#8 private key. PEM files are capped at 256 KiB, bundles at
   32 certificates, and workspaces at 32 profiles.
4. Check PEM files validates parsing and key pairing. It does not contact a server,
   certify certificate validity, install trust, or save the profile.
5. Save profile persists its metadata/file references immediately. Close the dialog.
6. Open a REST request's settings and select its TLS certificate profile. Save the
   request normally. A collection run uses that saved selection.

The final request URL, after variables/scripts, must match the profile origin
including the port. Selected profiles reject insecure certificate/hostname
overrides. Redirects cannot leave the origin or downgrade to HTTP. Client identity
profiles reject configured proxies in v1. Normal requests retain system trust;
custom roots are scoped to the selected request client, not installed globally.

Deleting or disabling a profile never silently removes a request's requirement.
Missing files, invalid PEM, mismatched keys and missing/disabled profiles fail with
visible feedback. Select a replacement, or explicitly select system trust/no client
certificate if that is the intended change. Existing in-flight requests retain
their captured transport material; edits affect subsequent execution.

## Local HTTPS and mTLS

In Local Services > Network > HTTP, choose a server certificate and PKCS#8 key.
Leave all TLS fields empty for plain HTTP. Choose a client CA to require a valid
client certificate on every connection; omit it for ordinary HTTPS. Stop before
changing configuration. Existing route matching, response bodies/status/headers,
delays and endpoint actions work unchanged over HTTPS. Use a fixed loopback port
for repeatable profiles: restarting a service bound to port 0 can change its origin,
so the request profile must then be explicitly updated.

HTTPS fixtures are loopback-only even when external binding is checked.
Handshakes have a three-second timeout; shutdown bounds in-flight connections.
These are development fixtures, not an internet-facing production service.

Checked-in files at rustman-core/crates/rustman-network/tests/fixtures/tls are
PUBLIC test credentials. server.pem/server-key.pem configure the local service;
ca.pem supplies private trust and the optional client-auth CA;
client.pem/client-key.pem configure the request identity. Never install the test
CA into OS trust or use these keys outside isolated loopback testing.

## Portability and Limits

Only paths and metadata are persisted, never PEM private-key bytes. Runtime key
buffers use zeroizing ownership where Rustman handles the raw files. This is not
a guarantee about all allocator/provider copies or OS swap.

Native collection exchange omits profile definitions and invalidates selected
local references. An imported TLS-dependent request must explicitly select a local
profile; matching a foreign profile UUID never activates local credentials.
Request code export currently refuses selected TLS profiles instead of producing
an incomplete command. File contents are not exported to runner summaries.

No encrypted keys, PKCS#12/PFX, automatic certificate issuance, revocation editor,
OS keychain integration, certificate discovery or live reload. GraphQL, streaming
and raw TCP/UDP do not inherit these REST profiles. They retain their existing TLS
capabilities and restrictions.
