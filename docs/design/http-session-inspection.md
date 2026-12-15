# HTTP session inspection

Protocol API exposes a metadata-only cookie inspection port. Application policy
prepares a pre-script, headers-only request context using existing environment,
authorization and proxy resolution. Neither inspector executes a script, reads a
body file, sends a request nor writes resolved values to saved templates. The view
identifies the context as a preview, not the final post-script wire request.

Cookie values, URL userinfo/path/query values, header values and body content are
excluded from inspection DTOs. Names/domain/path remain visible cookie metadata,
not a promise that arbitrary user/server text has been secret-scanned. Limit each
cookie inventory to 256 entries and show its total count/truncation. The jar stays
session-only; no serde persistence or backup inventory is introduced. Explicit
remove/clear affect future requests; in-flight requests may still set new cookies.

The native dialog uses gpui-component controls and dialog-owned state. Completion
is fenced by an inspection identity and must not reopen a dismissed/stale dialog.
Removal refreshes the snapshot; clearing requires an explicit confirmation.

Upstream references:
- https://github.com/pfernie/reqwest_cookie_store
- https://github.com/pfernie/cookie_store
- https://docs.rs/reqwest/0.12.23/reqwest/cookie/struct.Jar.html
