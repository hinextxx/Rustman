# Redis Debugging Boundary

## Read operations

Redis requires a trusted literal IP address and a plaintext connection. DNS, TLS, authentication and cluster redirects are unsupported.

Open Realtime / Redis, enter an explicit trusted IP endpoint including port and
database, then Connect. Choose a typed operation, enter a Text or Hex key and
Execute. SCAN uses a separate Text/Hex MATCH pattern and a COUNT hint; Next page
is deliberate and unavailable if the authored inputs no longer match that page.
Use key fills GET but does not send it. Export value writes the complete received
byte vector, not the on-screen preview. Save stores authoring only; restart does
not reconnect or execute. Disconnect before switching Redis requests.

## PubSub

One subscription connection binds one immutable exact channel or pattern. Changing
that binding requires explicit close and a fresh session identity. Queued messages
retain their original identity and must never acquire authority from a replacement
subscription. Subscribe completes only after the broker acknowledgement. Unsubscribe
waits for its acknowledgement, then closes the driver; timeout/cancel closes the
same connection without retry. Ordinary close/drop does not claim broker processing.

Use the public RESP3 push callback, not redis-rs's unbounded RESP2 PubSub API.
The callback converts only the expected Message/PMessage shape, validates the
original binding, and admits at most 32 messages with 64 KiB combined decoded
channel/pattern/payload bytes each. Overflow, invalid shape or excessive decoded
size signals the owner to close; returning a callback error alone does not stop
the upstream driver. These are retained-data bounds, not hostile decoder bounds.
Empty/binary channel names and payloads remain exact bytes. Redis glob matching
belongs to the server, not a locally implemented matcher.

PubSub is not scoped to the selected Redis database. The UI must state this
explicitly rather than imply that `/0` isolates subscriptions from `/1`. PUBLISH's
receiver count does not prove processing or durable delivery. No sharded PubSub,
cluster topology, automatic resubscribe, durable queue, hidden publish or raw
command execution is included. Existing literal-IP plaintext restrictions remain;
no new credentials or TLS claims follow from this loopback evidence.

## Reviewed writes

Writes are a separate capability beside Reads and PubSub. Enter the trusted
literal-IP endpoint and database, exact key/value encoding, condition and expiry.
The default NX condition creates only absent keys. XX replaces existing keys only;
Create or replace removes that protection. SET may replace a value of any type.
Keep existing TTL does not assign an expiry to a new key; Remove expiry makes the
key persistent, while Expire after specifies a positive millisecond duration.

Review SET (or the Send shortcut from the editor) freezes resolved inputs without
network I/O. Inspect the endpoint/database, key, bytes, condition and TTL in the
bounded scrollable dialog. Export reviewed value saves those exact bytes, not a
formatted preview. Cancel discards the review. Apply SET once consumes it; expired
or changed reviews require a new review, never silent replacement authority.

The write result retains its submitted scope even after subsequent editor changes.
An acknowledged SET, condition-not-met no-op, rejected command and unconfirmed
outcome are different results. Cancellation after possible admission does not undo
a write. An unconfirmed result may mean the key changed; inspect independently
instead of retrying blindly. Reads require separate explicit Connect/Execute;
there is no automatic readback, retry, deletion or rollback.

Save persists authoring only. Reopening never restores a connection, a result,
a review capability or a pending mutation. Reads, subscriptions, publications and
writes have separate owners; terminal application shutdown drains all four.
