//! Deterministic, inert portable inputs for isolated native acceptance.
use rustman_application::{
    domain::{
        request::{
            HttpBody, HttpDefinition, InputRow, ProtocolDefinition, RequestDefinition, Scripts,
        },
        runner::{FixtureKind, RunOptions, WorkflowFixture},
        runner_rules::{Assertion, StepRules},
    },
    workflow_bundle,
};
use serde_json::{json, Value};
use std::{io::Write, path::PathBuf};

fn bundle(name: &str, count: usize, large: bool) -> Value {
    let requests = (0..count)
        .map(|index| {
            let mut http = HttpDefinition {
                url: "{{HTTP_URL}}/health".into(),
                scripts: Scripts {
                    before: Some("console.log('acceptance before');".into()),
                    after: Some("console.log('acceptance after');".into()),
                },
                ..Default::default()
            };
            if large {
                http.headers = (0..64)
                    .map(|row| InputRow {
                        key: format!("X-Acceptance-{row}"),
                        value: format!("row-{index}-{row}-{}", "bounded".repeat(4)),
                        enabled: true,
                    })
                    .collect();
                if index == 0 {
                    http.body = HttpBody::Text {
                        media_type: Some("application/json".into()),
                        content: serde_json::to_string_pretty(&json!({
                            "lines": (0..1000).map(|i| format!("row-{i}-\u{4e2d}\u{6587}-\r\n")).collect::<Vec<_>>(),
                            "long_line": "a".repeat(32768)
                        })).unwrap(),
                    };
                    http.scripts.before = Some("// bounded editor line\n".repeat(300));
                }
            }
            json!({"collection": 0, "definition": RequestDefinition::new(
                format!("{name} request {:03}", index + 1), ProtocolDefinition::Http(http)
            )})
        })
        .collect::<Vec<_>>();
    json!({
        "format": "rustman-workflow", "version": 1,
        "data": {
            "format": "rustman-collections", "version": 1,
            "credentials_included": false,
            "collections": [{"id": 0, "parent": null, "name": name}],
            "requests": requests, "environments": []
        },
        "profiles": [{
            "name": name, "collection": 0, "requests": (0..count).collect::<Vec<_>>(),
            "environment": null, "options": RunOptions::default(),
            "fixtures": [WorkflowFixture { configuration: None, kind: FixtureKind::Http, variable: "HTTP_URL".into() }],
            "rules": [{"request": 0, "rules": StepRules { assertions: vec![Assertion::Status { code: 200 }], extractors: vec![] }}]
        }],
        "excluded_authentication": []
    })
}

fn cases() -> Vec<(&'static str, Value, bool)> {
    let small = bundle("Acceptance small", 1, false);
    let mut invalid = small.clone();
    invalid["version"] = json!(999);
    vec![
        ("small.json", small, true),
        (
            "populated.json",
            bundle("Acceptance populated", 32, false),
            true,
        ),
        (
            "large.json",
            bundle("Acceptance bounded large", 100, true),
            true,
        ),
        ("invalid.json", invalid, false),
    ]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let output = PathBuf::from(
        args.next()
            .ok_or("Specify a new absolute output directory")?,
    );
    if !output.is_absolute() || args.next().is_some() {
        return Err("Specify one new absolute output directory".into());
    }
    std::fs::create_dir(&output)?;
    for (name, value, valid) in cases() {
        let text = serde_json::to_string_pretty(&value)?;
        if workflow_bundle::inspect(&text).is_ok() != valid {
            return Err(format!("Unexpected acceptance fixture validation: {name}").into());
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output.join(name))?;
        file.write_all(text.as_bytes())?;
    }
    println!("Prepared four inert acceptance datasets; no workspace or network was opened.");
    Ok(())
}
