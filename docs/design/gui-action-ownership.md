# GUI Action Ownership

The application layer remains the execution/persistence authority. These modules
compose native controls, collect drafts and deliver typed commands/events; they
do not implement protocol stacks or change saved formats.

| Root | Extracted owner | Responsibility |
| --- | --- | --- |
| Industrial actions | client_operations | Explicit connect/disconnect/read/write/inspection admission |
| Industrial actions | service_lifecycle | Independent Modbus/OPC UA service Start/Stop |
| Industrial actions | point_definitions | Inactive definition selection/editing/exchange/table synchronization |
| Industrial actions | navigation | Protocol/operation presentation transitions |
| Industrial actions | events | Revision-scoped completion, retained values and bounded diagnostics |
| Realtime actions | subscriptions | MQTT definition inputs and explicit subscribe/remove commands |
| Realtime actions | events | Session/execution-scoped protocol event projection |
| REST actions | editors | Key/value and WebSocket protocol input subscriptions/table projection |
| REST actions | bulk | Explicit table/bulk conversion and native editor state |
| REST actions | exchange | Reviewed code generation and cURL import dialog |
