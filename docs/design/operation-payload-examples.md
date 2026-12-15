# Operation Payload Examples

REST, GraphQL and gRPC share the bounded request-example repository and native
dialog. Each saved request owns up to 16 uniquely named examples, each at most
16 KiB serialized and at most 128 KiB combined. Storage uses the workspace
revision fence and example revision; deleting the request removes its examples.

- REST stores the existing supported manual body kinds, excluding files/multipart.
- GraphQL stores query, variables and operation name only.
- gRPC stores method identity and one JSON message draft. Loading requires the
  same selected method and an idle call. It does not import descriptors or queue
  a client-stream message. Execution still validates against the current schema.
- No endpoint, header, credential, connection state or response is captured.
  Arbitrary body text can still contain secrets; the dialog warns before storing.
- Loading requires explicit replacement confirmation bound to current content.
  It changes draft content only. Save, Connect and Run remain explicit.
- Incomplete authoring and template input may be stored. An example is not a
  validated or successful protocol execution.

The existing `native-payload-examples` namespace participates in workspace
capture/validation and owner deletion. Collection duplication/export does not
copy examples. Protocol replacement with stored examples is rejected; changing
a gRPC method retains its original method-bound examples rather than relabeling
them as valid for a new method.

Verification uses a real Turso worker with mixed REST/GraphQL/gRPC owners,
conflict/cross-protocol checks, archive capture and restart. Native acceptance
is separately recorded in the maturity verification ledger.
