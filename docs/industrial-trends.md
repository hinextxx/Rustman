# Industrial Client Trends

Use Trend beside a point value in a client point list or an OPC UA monitoring
group. Acquisition remains a separate explicit action: start polling or subscribe.
Opening a chart does not connect, read, subscribe or write. Services continue to
expose their points independently; no service-to-client configuration is copied.

## Display Contract

- Up to four explicitly selected series in the active list/monitoring scope,
  at most 128 in-memory samples each. Click a selected point's Trend action again
  to remove it. Closing the panel discards every series. Nothing is persisted or
  restarted automatically. Each chart uses a separate scale, not a shared unit.
- Reuse GPUI Kit LineChart without modifying the library. The horizontal axis is
  sample order, not proportional elapsed time. At most three short ticks show
  the sample number within the current retained segment; numbers shift when the
  128-sample window rolls forward. Hover shows that number and the numeric value.
  Exact local receipt times remain in the point table and retained-outcome
  inspector. This is not a lossless notification recorder.
- Duplicate latest-value snapshots do not create new observations. Bad quality,
  failed reads, disabled points, stop and recovery break the segment. Only the
  newest contiguous segment is shown; older segments are discarded with a gap
  notice until fresh data arrives. Changing endpoint/session or list/group clears
  history. Selecting another trend does not erase the other selected series.
- Compact windows use a smaller trend panel so table rows remain visible. Opening
  point/group settings temporarily hides the chart without starting or stopping
  acquisition; closing the settings restores the selected series. A horizontal
  scrollbar keeps multiple charts accessible at compact widths.
- Exact device values remain in the table. The chart accepts finite scalar
  numbers, booleans and a single scalar inside an adapter result list. Multi-value
  arrays, structures and text are not implicitly flattened or parsed.
- Integers outside the exact f64 integer range (+/- 2^53) and nonzero floating
  magnitudes outside 1e-30..1e30 are not plotted. They remain visible in the table.
- At least two observations are needed. A constant series has a degenerate
  domain; show its constant value and sample count instead
  of modifying upstream code or adding fabricated nonzero samples.
