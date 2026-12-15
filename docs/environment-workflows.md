# Environment Editing and Variable Inspection

Open the Environments sidebar, create or select an environment, then choose Edit.
The larger table edits that environment without changing the selected request.
Click a key/value cell to edit it. Tab and Shift-Tab move between cells; pasted
multiline values keep their original line breaks. Enabled controls whether a
variable participates in template substitution. Row ordering and removal affect
the draft only.

Save environment (or the native Save shortcut inside the editor) commits all rows
with the captured record revision. The Saved state appears after storage confirms
the write. Discard restores the editor's saved baseline. Close and Quit protect
dirty edits; a failed Save retains them. If another action changed the saved
environment, close and reopen the editor to obtain a fresh revision before saving.

Table actions provides Paste table, CSV/TSV copy and file export. Paste requires
key/value column headers; enabled is optional and defaults to true. Review rows,
choose Append or Replace, then Apply to draft. Save is still separate. Duplicate
or blank variable names reject the entire candidate, including collisions with
existing rows during Append. Nothing is silently overwritten or deduplicated.
Values retain whitespace, empty strings, quotes, tabs and line breaks. Unknown
columns are rejected. Limits are 1024 rows and 2 MiB.

Environment values and exported files are plaintext. Copy/export includes values
exactly, including spreadsheet formula-like text; review the destination and
content before sharing. Masked authentication inputs are a separate capability.

From an endpoint's variable button, choose Inspect variable context. The frozen
table shows request, selected-environment and dynamic definitions in precedence
order. Disabled rows do not take precedence; the first enabled definition wins.
The inspector reports unresolved and recursive references without sending traffic,
executing scripts or reading body files. Close and reopen to refresh after edits
or environment selection changes.

REST, GraphQL and gRPC inspect their supported literal request fields. Other
existing endpoint-variable entry points inspect the endpoint only. Collection
defaults, script-generated changes and session security are outside this snapshot.
An Available or References resolved result does not establish final request,
credential, file, JSON, schema or endpoint validity. Work/expansion limits are
reported as Not checked rather than passed.
