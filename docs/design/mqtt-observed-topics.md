# MQTT Observed Topics

The application inventory retains received topic metadata, never payloads. It is
bounded to 256 topics and 128 KiB of names/timestamps. Oldest topics are evicted;
counts restart after eviction or connection replacement. This is not broker-wide
discovery or evidence of the broker's current retained store.

The GPUI Kit selector opens an immutable inventory snapshot. Selecting a topic
only changes the publish draft. Workspace, request and connection generation are
checked before applying it. Publication always remains explicit.

Empty Text/Hex payloads are valid. Retained empty publication requires a second
confirmation, captures exact topic/QoS, and checks the same ownership fences plus
Connected state. Feedback distinguishes local queue/transmission from broker
acknowledgement and never claims independent proof of retained-store deletion.
