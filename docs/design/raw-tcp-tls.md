# Raw TCP TLS

## Client

Plain `host:port` remains explicit plaintext. `tcps://host:port` enables TLS with
normal server identity verification and system roots. No default port, path,
credentials, invalid-certificate toggle or fallback to plaintext is accepted.

Saved SocketDraft profiles are file references. Exact tcps scheme/host/port
scope is independent of HTTPS and MQTT scopes. Existing bounded application
certificate preparation provides private roots and optional client identity;
only temporary captured material reaches rustls/tokio-rustls public APIs.
Imported local profile references become unavailable, not system-trust defaults.

The GUI reuses Settings profiles and the TLS selector. Connection preparation is
cancelable and fenced by workspace, request, session and attempt identity. A
single timeout covers TCP connect and TLS handshake. Cancel drops the transport;
partial sends remain ambiguous and close rather than retry. RX remains stream
fragments, not messages. No TLS changes are made to UDP.

Current Runner custom-profile raw TCP preparation fails closed; it never ignores
a selected identity. Desktop integration does not imply Runner feature parity.

## Service

TCP services accept an independent PEM server chain/key and optional client CA.
The existing bounded file loader builds rustls server state before binding. Raw
TCP advertises no HTTP ALPN. Handshakes have a three-second bound and count toward
the connection limit. Stop cancels handshake, delay and I/O tasks and releases
listeners. Echo/fixed/no-response/close-after-read remain stream-fragment policies.
A configured secure listener never retries plaintext; TLS alerts are legitimate
handshake failures, not application replies. UDP rejects TLS configuration.
