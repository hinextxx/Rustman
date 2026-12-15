# Experimental SNMP Workflows

Rustman provides independent client, read-only agent, notification receiver and
one-shot sender workspaces through unchanged async-snmp 0.18.1 public APIs.
Support is experimental and limited to plaintext v2c over UDP. SNMPv3, SET,
MIB names and durable notification delivery are unsupported.

## Client

1. Open Industrial / SNMP. Enter the external agent host, port, timeout and community.
2. Connect explicitly. UDP session preparation is not proof that an agent exists.
3. Select GET, GETNEXT, GETBULK or Walk and enter numeric OIDs. Walk accepts one
   subtree and exposes row/page budgets; a partial bounded result is not a full MIB.
4. Read explicitly, or opt into Poll. Stop polling/Cancel does not replay a read.
5. Inspect exact typed values and exception results in the read-only table.
   Disconnect retires the owner; retained results are not fresh observations.
6. Save definitions explicitly. Reopen is inactive with an empty community.

## Read-Only Agent

1. Open Industrial Services / SNMP / Read-only agent.
2. Configure an explicit bind address and numeric read subtree. A loopback bind
   with port 0 selects an available port; use the reported endpoint after Start.
3. Add point, then edit Numeric OID, Name, Wire type and Saved seed inline.
   OctetString uses a JSON byte array such as `[0,255,128]`. Counter64 retains
   exact unsigned integers, including `18446744073709551615`.
4. Save persists only definitions/seeds. Enter an unsaved community and Start.
   Non-loopback binding requires a separate explicit acknowledgement.
5. A configured independent external client may read the subtree. Local runtime
   value editing updates the running agent only; it neither sends SET nor emits
   notifications. Saved seeds remain unchanged.
6. Stop before changing definitions. Restart uses saved/draft seeds, not the last
   live values. Reopen never starts the listener or restores its community.

## Notification Receiver

1. Open Industrial Services / SNMP / Notification receiver.
2. Enter Bind address, 1..16 Allowed source IPs and an unsaved community. The
   allowlist is source admission, not authenticated peer identity.
3. Start explicitly. Configure an independent sender using the displayed bound
   address. Rustman does not copy another module's connection configuration.
4. Inspect event kind, source, exact bindings and local Inform ACK result.
   A local ACK attempt is not proof of sender receipt or durable retention.
5. The receiver retains at most 128 events and 256 KiB, with 8 KiB datagrams and
   16 additional bindings. Eviction/rejection counters expose bounded retention.
   Malformed/wrong-community packets rejected upstream are not necessarily
   included in Rustman's policy rejection count.
6. Stop leaves visibly stale observations; a fresh Start begins a new generation.
   Save stores bind/source admission only. Reopen has no listener or event history.

## Notification Sender

1. Open Industrial Services / SNMP / Notification sender.
2. Enter Receiver host, Port, unsaved Community and Timeout ms. Select Trap or
   Inform, then enter Notification OID and Uptime ticks in hundredths of a second.
3. Add binding and edit the numeric OID, Wire type and exact Value inline.
   Changing type deliberately resets the draft value. Right-click offers draft
   deletion. At most 16 additional bindings and a 4 KiB send command are admitted.
4. Save does not send. Send once performs exactly one requested operation, without
   automatic retries. Cancel/timeout reports uncertain delivery rather than success.
5. Trap completion means local datagram submission. Inform completion means an
   observed receiver acknowledgement, not application processing or persistence.
6. Reopen retains definitions only: no community, last outcome, pending operation
   or automatic notification. Agent runtime edits do not trigger this sender.

## Safety and Ownership

Community strings are plaintext on the wire and remain session-only in these
workspaces. Do not send sensitive data over an untrusted network. Saved values,
bindings and exported observations may themselves contain secrets; they are not
a vault. Client and service definitions are independent product capabilities for
external peers. Internal loopback fixtures are development evidence, not a
service-to-client product handoff.
