# Portable fixture configuration

Portable fixtures reuse the existing HTTP, GraphQL and gRPC Local Services adapters.
The domain retains bounded inert JSON configuration, not simulator identities or
ports; the application converts it into the existing typed simulator settings
and validates every fixture before opening any listener. This avoids importing
transport ports into the domain or maintaining a second server configuration
parser. Serde rejects unsupported fields at each configuration level.

Allowed content is HTTP routes/status/headers/body/delay, GraphQL greeting/counter
and finite subscription settings, and gRPC response prefix/status/delay/finite
stream settings. TLS files, required authorization, bind/exposure overrides and
script hooks are rejected, never silently removed. Run-local fixtures always
use fresh loopback ports and their existing owned cleanup lease.

The native Runner dialog can copy the current Local Services configuration or
edit its bounded JSON using gpui-component Input. Neither edit, Save nor import
starts services. Portable configuration is explicit exported content and may
contain private response text; Debug and bundle inspection summaries omit it.
Bundles with custom configuration use format version 2; version 1 remains a
basic-fixture input only, never a silent fallback for custom settings.

Verification covers all typed settings, unsupported fields/files/credentials,
oversize input, preflight before the first listener, custom response assertions,
GUI configuration capture, export/import, headless equivalence, cancellation and
unrelated manually owned service survival.
