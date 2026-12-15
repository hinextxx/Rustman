# Raw Serial

Realtime > Serial is an unframed byte-stream client. It uses the shared
`rustman-serial` transport through the application session boundary, not a device
handle in GPUI. Modbus RTU uses the same opening/configuration implementation.

## Configuration and Operation

- Select a native device path (for example `/dev/cu.usbserial-...` or `COM3`),
  baud rate, 5-8 data bits, None/Even/Odd parity, 1-2 stop bits and flow control.
- Connect explicitly; saved requests never automatically open serial hardware.
- Send Text or Hex. No newline, delimiter, CRC or protocol frame is added.
  Sends accept 1-65536 decoded bytes and a 1-300000 ms deadline.
- Text display uses lossy UTF-8 for non-text bytes; Hex preserves exact bytes.
  RX records are read fragments, not guaranteed application-message boundaries.
- Send completion means acceptance into the OS buffer, not remote acknowledgement
  or a drained wire. A failed/cancelled partial send closes the port; do not blindly
  retry non-idempotent commands because some bytes may already have been sent.
- Traffic retains at most 256 records and 1 MiB of original bytes. Receive event
  backpressure closes the port rather than accumulating an unbounded queue.
- Save persists name, framing, device, timeout, encoding and payload through the
  existing Turso workspace. Saving the current draft keeps its live connection,
  traffic and counters; selecting a different request closes the previous port.
  Reopen the saved request from Collections.
- Disconnect or quitting releases the owned stream. Connection fields cannot be
  edited while connected. Configuration errors remain visible after disconnect.
