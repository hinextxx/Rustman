# Frozen Traffic Inspection

Inspect captures the current retained/filter-matching rows into an independent
session. WebSocket, SSE, Socket.IO, MQTT, TCP, UDP, GraphQL subscription and Serial
traffic share the inspector. No pause/disconnect command is sent to acquisition.

The snapshot owns at most 1000 rows and 2 MiB of text/byte fields. Capture skips
are counted. Earlier live-queue eviction is not recoverable and is explicitly
described as incomplete history, not reported as a fabricated loss count.
Changing a filter does not retarget the selected row; Previous/Next walks matching
snapshot indices. Copy and export refer only to the frozen data, even after live
Clear, retention eviction or request navigation. Closing releases the snapshot.

Search is literal, case-sensitive and bounded to 256 bytes, with optional
`hex:` byte search through the existing query implementation. Preview uses the
existing 32 KiB / 400-line cap; full retained bytes remain available in JSON export.
MQTT QoS/Retain/DUP metadata and transport semantics accompany the selected row.
Display text is not relabeled as exact bytes. No persistent traffic archive or
lossless acquisition guarantee is introduced.

The standalone frozen traffic process example uses actual TCP acquisition,
clears/replaces live data, verifies immutable old bytes and continued new receipt,
then checks row bounds, binary search and export. Native acceptance follows in
the combined realtime pass; compilation is not a native UI result.
