# HTTP Execution Boundary

The desktop captures immutable request inputs and starts a supervised Tokio task.
`rustman-application::http_execution::execute_http_request` owns the use case:

1. Honor cancellation, run the pre-request script through `ScriptExecutor`, and
   capture variable resolution inputs.
2. Prepare protocol inputs through an injected `ArtifactReader` and proxy settings.
3. Open an owned `HttpTransportSession` containing the existing protocol command
   and event ports; connect, execute, filter unrelated events, and await a terminal
   result. Dropping the session always sends Shutdown, including early failures.
4. Run a configured post-request script and return response data plus environment
   changes tagged with the original record revision. The catalog still enforces
   revision checks when committing changes.

The application does not construct HTTP adapters, cookie stores, widgets, files,
or database connections. The desktop composes a cookie-aware adapter/runtime,
converts the headless response to its GUI snapshot, and reports a task panic as
a terminal failure. WebSocket script display conversion remains in the desktop;
this extraction does not claim all desktop workflows have been relocated.

UTF-8 response conversion transfers its byte buffer rather than cloning it.
Requests without a post-script do not clone the body into an unused script input.
JSON formatting and scripts can still allocate bounded response-sized buffers.
