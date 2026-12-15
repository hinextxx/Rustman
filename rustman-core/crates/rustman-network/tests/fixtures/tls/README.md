# Public TLS Test Fixtures

These unencrypted keys are PUBLIC, exclusively for loopback development/tests.
Never install these CAs into system trust, use the keys in production, or bind a
test service with them to a non-loopback address.

Certificates cover localhost, 127.0.0.1 and ::1 until 2040, except deliberately
expired/wrong-host/wrong-client fixtures. Tests consume static PEM files using
Rust libraries; Python/cryptography are only optional regeneration tools.
No real credentials, OpenSSL runtime or native crypto providers are required.
