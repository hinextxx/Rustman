# Collection HTTP Defaults

## Ownership

Collection menu > HTTP defaults edits an exact-origin header set and optional
session API key/OAuth reference. Credential values are never persisted. Configure
session auth on a REST request, then explicitly adopt that configuration.
Request settings > Collection defaults selects header/auth modes independently.
Save defaults is a separate explicit commit, not Save request or Send.

Application policy owns validation, resolution, optimistic persistence and portable
indexes. GUI state holds staged GPUI Kit inputs; the transport receives a resolved
request, not a collection tree. No third-party code or dependencies change.

## Resolution

- Unconfigured requests use Override: request-local behavior is unchanged.
- Inherit headers merges ancestors root-first. Descendant and request rows override
  matching names case-insensitively. Disabled rows suppress matching defaults.
- Disabled headers removes manual rows, not required transport-generated headers.
- Inherit authentication selects the nearest ancestor session reference. Removing
  a collection default exposes the parent; request Disabled suppresses configured
  auth. Cookies and explicit query parameters are separate.
- Source inspection shows header names and owners, never values. It is pre-script.

Scope is checked against the final templated URL after pre-request scripts. Every
used ancestor must match that exact HTTP(S) origin. Redirects are disabled whenever
defaults are used: arbitrary headers may contain secrets. Reserved routing, cookie
and authorization headers cannot be collection defaults. Manual Authorization
headers must be removed before Inherit/Disabled auth is selected.

Send, session inspection and code export share resolution. Code export still
rejects live session authentication. In-flight requests use captured defaults;
edits affect only future requests. Basic/Bearer literal collection auth is absent.

## Persistence and movement

The `native-http-defaults` workspace sidecar is limited to 256 KiB, 1024 configured
owners, 64 headers per collection, 128-byte names and 4096-byte values. Duplicate
JSON owners, unknown fields, dangling/cross-protocol references are rejected.
Writes use both the record revision and catalog workspace fence.

Copies retain an item's defaults in that item's creation transaction. Deletion
removes defaults in the catalog deletion transaction. Existing subtree copy/delete
traversal is not claimed to be a whole-subtree atomic transaction.

Move has a saved-state before/after source preview (32 requests, 12 inherited header
names per request). Confirmation is fenced by the reviewed workspace revision.
Drafts remain untouched; final script-dependent origin checking stays on Send.

Workspace backups include and validate the sidecar. Portable archives clear default
header values and retain configuration references, never runtime credentials.
Native collection exchange exports selected owners using file-local indexes;
import remaps owners atomically and invalidates session/TLS references. Exclude
credentials clears all default header values. The extended envelope retains the
existing 2 MiB import bound.

## Qualification boundary

Runner/workflow bundles do not yet capture a post-script defaults plan. They reject
non-Override requests rather than silently executing without their defaults.
This is a maintenance guard, not new Runner functionality. Loopback evidence is
not external-service/device qualification. Native UI acceptance remains separate.
