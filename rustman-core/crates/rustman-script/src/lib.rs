//! Boa-backed script worker. The host communicates with this crate only through JSON over stdio.

use std::io::{Read, Write};

use boa_engine::error::EngineError;
use boa_engine::{Context, Source};
use rustman_script_api::{
    MAX_SCRIPT_BYTES, MAX_SCRIPT_TEST_RESULT_BYTES, MAX_SCRIPT_TEST_RESULTS,
    MAX_WORKER_INPUT_BYTES, MAX_WORKER_OUTPUT_BYTES, SCRIPT_PROTOCOL_VERSION, ScriptFailure,
    ScriptFailureKind, ScriptInput, ScriptOutput, ScriptPhase, WorkerRequest, WorkerResponse,
};

const MAX_LOOP_ITERATIONS: u64 = 1_000_000;
const MAX_RECURSION_DEPTH: usize = 128;
const MAX_STACK_SIZE: usize = 2_048;
const MAX_BACKTRACE_FRAMES: usize = 20;

pub fn run_worker_stdio() -> std::io::Result<()> {
    std::io::stdout().write_all(rustman_script_api::SCRIPT_WORKER_READY)?;
    std::io::stdout().flush()?;
    let mut input = Vec::new();
    std::io::stdin()
        .take((MAX_WORKER_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)?;
    let response = worker_response(&input);
    let mut encoded = serde_json::to_vec(&response).unwrap_or_else(|error| {
        fallback_response(format!("Could not encode script worker response: {error}"))
    });
    if encoded.len() > MAX_WORKER_OUTPUT_BYTES {
        encoded = fallback_response("Script output exceeded the worker limit".into());
    }
    std::io::stdout().write_all(&encoded)
}

pub fn execute(input: ScriptInput) -> Result<ScriptOutput, ScriptFailure> {
    validate_input(&input)?;
    let input_json = serde_json::to_string(&input).map_err(worker_failure)?;
    let source = worker_source(&input_json, &input.source);
    if source.len() > MAX_WORKER_INPUT_BYTES {
        return Err(limit_failure("Combined script input is too large"));
    }

    let mut context = Context::default();
    let limits = context.runtime_limits_mut();
    limits.set_loop_iteration_limit(MAX_LOOP_ITERATIONS);
    limits.set_recursion_limit(MAX_RECURSION_DEPTH);
    limits.set_stack_size_limit(MAX_STACK_SIZE);
    limits.set_backtrace_limit(MAX_BACKTRACE_FRAMES);

    let value = context
        .eval(Source::from_bytes(&source))
        .map_err(script_failure)?;
    let Some(value) = value.as_string() else {
        return Err(worker_failure("Script worker returned a non-string value"));
    };
    let encoded = value.to_std_string_escaped();
    if encoded.len() > MAX_WORKER_OUTPUT_BYTES {
        return Err(limit_failure("Script output is too large"));
    }
    let output: ScriptOutput = serde_json::from_str(&encoded).map_err(|error| ScriptFailure {
        kind: ScriptFailureKind::InvalidInput,
        message: format!("Script produced an invalid result: {error}"),
    })?;
    validate_output(&input, &output)?;
    Ok(output)
}

fn worker_response(input: &[u8]) -> WorkerResponse {
    let result = if input.len() > MAX_WORKER_INPUT_BYTES {
        Err(limit_failure("Script worker input is too large"))
    } else {
        serde_json::from_slice::<WorkerRequest>(input)
            .map_err(|error| ScriptFailure {
                kind: ScriptFailureKind::InvalidInput,
                message: format!("Invalid script worker request: {error}"),
            })
            .and_then(|request| {
                if request.version != SCRIPT_PROTOCOL_VERSION {
                    Err(ScriptFailure {
                        kind: ScriptFailureKind::InvalidInput,
                        message: "Unsupported script worker protocol version".into(),
                    })
                } else {
                    execute(request.input)
                }
            })
    };
    WorkerResponse {
        version: SCRIPT_PROTOCOL_VERSION,
        result,
    }
}

fn validate_input(input: &ScriptInput) -> Result<(), ScriptFailure> {
    if input.source.len() > MAX_SCRIPT_BYTES {
        return Err(limit_failure("Script source is too large"));
    }
    let valid_phase = match input.phase {
        ScriptPhase::PreRequest => input.request.is_some() && input.response.is_none(),
        ScriptPhase::PostRequest => input.request.is_none() && input.response.is_some(),
    };
    if !valid_phase {
        return Err(ScriptFailure {
            kind: ScriptFailureKind::InvalidInput,
            message: "Script phase input does not match its request/response contract".into(),
        });
    }
    Ok(())
}

fn validate_output(input: &ScriptInput, output: &ScriptOutput) -> Result<(), ScriptFailure> {
    let valid_phase = match input.phase {
        ScriptPhase::PreRequest => output.request.is_some() && output.response.is_none(),
        ScriptPhase::PostRequest => output.request.is_none() && output.response.is_some(),
    };
    if !valid_phase {
        return Err(ScriptFailure {
            kind: ScriptFailureKind::InvalidInput,
            message: "Script removed the active request or response object".into(),
        });
    }
    if input.environment.is_none() != output.environment.is_none() {
        return Err(ScriptFailure {
            kind: ScriptFailureKind::InvalidInput,
            message: "Scripts cannot create or remove the selected environment".into(),
        });
    }
    if matches!(input.phase, ScriptPhase::PreRequest) && !output.tests.is_empty() {
        return Err(ScriptFailure {
            kind: ScriptFailureKind::InvalidInput,
            message: "Pre-request scripts cannot produce test results".into(),
        });
    }
    if output.tests.len() > MAX_SCRIPT_TEST_RESULTS
        || output.tests.iter().fold(0usize, |size, result| {
            size.saturating_add(result.name.len())
                .saturating_add(result.message.as_deref().map_or(0, str::len))
        }) > MAX_SCRIPT_TEST_RESULT_BYTES
    {
        return Err(limit_failure("Script test results are too large"));
    }
    Ok(())
}

fn worker_source(input_json: &str, user_source: &str) -> String {
    format!(
        r#"(() => {{
"use strict";
const __input = {input_json};
const __stringify = JSON.stringify.bind(JSON);
const __consoleEntries = [];
let __consoleBytes = 0;
const __consoleLimit = 64 * 1024;
const __testResults = [];
let __testChars = 0;
const __testCountLimit = 256;
const __testCharLimit = 64 * 1024;
const __format = (value) => {{
    try {{
        const json = __stringify(value);
        return json === undefined ? String(value) : json;
    }} catch (_) {{
        return String(value);
    }}
}};
const __record = (level, values) => {{
    if (__consoleEntries.length >= 256 || __consoleBytes >= __consoleLimit) return;
    let message = values.map(__format).join(" ");
    const remaining = __consoleLimit - __consoleBytes;
    if (message.length > remaining) message = message.slice(0, remaining);
    __consoleBytes += message.length;
    __consoleEntries.push({{ level, message }});
}};
const console = Object.freeze({{
    log: (...values) => __record("log", values),
    info: (...values) => __record("info", values),
    warn: (...values) => __record("warn", values),
    error: (...values) => __record("error", values),
}});
const __recordTest = (name, passed, message) => {{
    if (__testResults.length >= __testCountLimit || __testChars >= __testCharLimit) return;
    const safeName = String(name).slice(0, 1024);
    const remaining = Math.max(0, __testCharLimit - __testChars - safeName.length);
    const safeMessage = message === null ? null : String(message).slice(0, Math.min(4096, remaining));
    __testChars += safeName.length + (safeMessage === null ? 0 : safeMessage.length);
    __testResults.push({{ name: safeName, passed, message: safeMessage }});
}};
const __display = (value) => {{
    const formatted = __format(value);
    return formatted === undefined ? String(value) : formatted;
}};
const __expect = (actual, negated = false) => {{
    const check = (condition, message) => {{
        const passed = negated ? !condition : condition;
        if (!passed) throw new Error(message);
    }};
    const relation = negated ? "not " : "";
    const level = (minimum) => {{
        const status = typeof actual === "number" ? actual : Number.parseInt(actual, 10);
        check(Number.isFinite(status) && status >= minimum && status < minimum + 100,
            `Expected ${{__display(actual)}} to ${{relation}}be a ${{minimum / 100}}xx status`);
    }};
    const matcher = {{
        toBe: (expected) => check(Object.is(actual, expected),
            `Expected ${{__display(actual)}} to ${{relation}}be ${{__display(expected)}}`),
        toBeLevel2xx: () => level(200),
        toBeLevel3xx: () => level(300),
        toBeLevel4xx: () => level(400),
        toBeLevel5xx: () => level(500),
        toBeType: (expected) => {{
            const supported = ["string", "boolean", "number", "object", "undefined", "bigint", "symbol", "function"];
            if (!supported.includes(expected)) throw new TypeError("Unsupported type expectation");
            check(typeof actual === expected,
                `Expected ${{__display(actual)}} to ${{relation}}be type ${{expected}}`);
        }},
        toHaveLength: (expected) => {{
            if (!Array.isArray(actual) && typeof actual !== "string") {{
                throw new TypeError("Expected toHaveLength to be called for an array or string");
            }}
            if (typeof expected !== "number") throw new TypeError("Length must be a number");
            check(actual.length === expected,
                `Expected value to ${{relation}}have length ${{expected}}`);
        }},
        toInclude: (expected) => {{
            if (!Array.isArray(actual) && typeof actual !== "string") {{
                throw new TypeError("Expected toInclude to be called for an array or string");
            }}
            check(actual.includes(expected),
                `Expected ${{__display(actual)}} to ${{relation}}include ${{__display(expected)}}`);
        }},
    }};
    Object.defineProperty(matcher, "not", {{
        enumerable: true,
        get: () => __expect(actual, !negated),
    }});
    return Object.freeze(matcher);
}};
const __environmentApi = Object.freeze({{
    get: (key) => env === null ? undefined : env[String(key)],
    set: (key, value) => {{
        if (env === null) throw new Error("No environment is selected");
        env[String(key)] = String(value);
    }},
    unset: (key) => {{
        if (env === null) throw new Error("No environment is selected");
        delete env[String(key)];
    }},
}});
const __responseView = () => {{
    if (response === null) return null;
    const statusText = response.status_code || "";
    const status = Number.parseInt(statusText, 10);
    let body = response.body;
    try {{
        body = JSON.parse(body);
    }} catch (_) {{}}
    return Object.freeze({{
        status: Number.isFinite(status) ? status : 0,
        statusText: Number.isFinite(status)
            ? statusText.slice(String(status).length).trim()
            : statusText,
        body,
        headers: Object.freeze(Object.fromEntries(
            response.headers.filter((header) => header.enabled).map((header) => [header.key, header.value])
        )),
        cookies: response.cookies,
        duration: response.duration,
    }});
}};
const pw = {{
    expect: (actual) => __expect(actual),
    test: (name, callback) => {{
        if (__input.phase !== "post_request") {{
            throw new Error("pw.test is only available in post-request scripts");
        }}
        if (typeof callback !== "function") {{
            __recordTest(name, false, "Test callback must be a function");
            return;
        }}
        try {{
            callback();
            __recordTest(name, true, null);
        }} catch (error) {{
            __recordTest(name, false, error && error.message ? error.message : String(error));
        }}
    }},
}};
Object.defineProperties(pw, {{
    env: {{ enumerable: true, value: __environmentApi }},
    request: {{ enumerable: true, get: () => request }},
    response: {{ enumerable: true, get: __responseView }},
}});
Object.freeze(pw);
const pretty_print = (value) => console.log(__stringify(value, null, 2));
let request = __input.request;
let response = __input.response;
let env = null;
if (__input.environment !== null) {{
    env = Object.create(null);
    for (const entry of __input.environment) env[entry.key] = entry.value;
}}

{user_source}

const __environment = env === null ? null : Object.entries(env).map(([key, value]) => {{
    if (typeof value !== "string") {{
        throw new TypeError(`Environment value for ${{key}} must be a string`);
    }}
    return {{ key, value }};
}});
return __stringify({{
    request,
    response,
    environment: __environment,
    console: __consoleEntries,
    tests: __testResults,
}});
}})()"#
    )
}

fn script_failure(error: boa_engine::JsError) -> ScriptFailure {
    let kind = if matches!(error.as_engine(), Some(EngineError::RuntimeLimit(_))) {
        ScriptFailureKind::ResourceLimit
    } else {
        ScriptFailureKind::Script
    };
    ScriptFailure {
        kind,
        message: error.to_string(),
    }
}

fn worker_failure(error: impl ToString) -> ScriptFailure {
    ScriptFailure {
        kind: ScriptFailureKind::Worker,
        message: error.to_string(),
    }
}

fn limit_failure(message: impl Into<String>) -> ScriptFailure {
    ScriptFailure {
        kind: ScriptFailureKind::ResourceLimit,
        message: message.into(),
    }
}

fn fallback_response(message: String) -> Vec<u8> {
    serde_json::to_vec(&WorkerResponse {
        version: SCRIPT_PROTOCOL_VERSION,
        result: Err(worker_failure(message)),
    })
    .expect("fallback worker response is serializable")
}
