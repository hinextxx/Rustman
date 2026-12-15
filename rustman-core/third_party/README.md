# Vendored dependency patches

Rustman vendors these crates to remove implicit TLS providers selected by upstream
manifests. Sources match the published crates except for the explicit patch below.

`patches/eioc-clean-close.patch` forwards clean WebSocket and Engine.IO server closure
to the namespace consumer. Without it, a Socket.IO client can remain Connected after
the server stops. It includes a sink-notification regression; Rustman's simulator
acceptance test covers server stop and reconnect using the production client.

| Crate | Published version | Upstream | Local manifest change |
| --- | --- | --- | --- |
| `eioc` | 0.5.0 | <https://github.com/Stanley5249/sioc-rs> | Disable the default AWS-LC-backed `rustls-tls` feature because Rustman supplies the WebSocket connector. |
| `rumqttc` | 0.25.1 | <https://github.com/bytebeamio/rumqtt> | Disable `rustls-webpki` defaults in the upstream no-provider feature path. |

The GPUI Kit 0.6.1 migration removes the obsolete `gpui_http_client` 0.2.2 patch.
The desktop uses the Kit facade without adding its optional Reqwest client;
Rustman's protocol clients continue to own network execution and TLS policy.

Rustman installs `rustls-graviola` before creating network clients.
Run `scripts/check-pure-rust-network.sh` from `rustman-core` to verify source
identity after applying only the recorded patch and reject native TLS or C-toolchain cryptography in the standalone
desktop dependency graph.
