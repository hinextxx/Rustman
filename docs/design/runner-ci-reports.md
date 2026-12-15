# Bounded CI report export

The Runner keeps the application RunReport and JSON envelope authoritative. JUnit
XML is an additional explicit output, not another executor or a replacement for
saved summaries. Both CLI run modes accept `--junit PATH` independently of
`--report PATH`. Canonical stdout, saved summary, JSON file and XML file are each
attempted; one output failure does not suppress the others. Exit code 4 reports
an output failure, while successful output preserves execution exit codes.

One request step is one test case; assertions remain step constraints. Names use
the saved request name plus numeric row/iteration identity. Passed steps have no
failure child, failed steps use failure, timeouts use error, and canceled or
unexecuted steps use skipped. Suite totals describe this mapping. Fixed status
messages omit response bodies, inputs, diagnostics and credential values. Saved
user-defined names are not secret-scanned. XML-invalid characters in names are
replaced at presentation only. Output remains bounded to 2 MiB.

Paths reuse owner-only atomic export publication and cannot alias each other,
the source bundle, the database directory or the executable. There are no implicit
report paths and no publication retries.
