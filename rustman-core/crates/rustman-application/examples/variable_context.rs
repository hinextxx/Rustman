//! Exercise the same name/resolution boundary used by endpoint authoring.
use rustman_application::environment::{DynamicValues, TemplateContext};
use std::collections::BTreeSet;

fn dynamic() -> DynamicValues {
    DynamicValues {
        now: "now".into(),
        timestamp: "123".into(),
        uuid_v4: "v4".into(),
        uuid_v7: "v7".into(),
    }
}

fn main() {
    let first = TemplateContext::capture(
        [("HOST", "environment-a"), ("FIRST", "secret-a")],
        dynamic(),
    )
    .with_precedence([("HOST", "request"), ("HOST", "ignored-duplicate")]);
    let second = TemplateContext::capture(
        [("HOST", "environment-b"), ("SECOND", "secret-b")],
        dynamic(),
    )
    .with_precedence([("HOST", "request")]);
    assert_eq!(
        first.resolve("{{HOST}}/{{TIMESTAMP}}").unwrap(),
        "request/123"
    );
    assert_eq!(
        second.resolve("{{HOST}}/{{TIMESTAMP}}").unwrap(),
        "request/123"
    );
    let names: BTreeSet<_> = second.variable_names().collect();
    assert!(names.contains("SECOND") && !names.contains("FIRST") && !names.contains("secret-b"));
    assert_eq!(
        second.unresolved_variables("{{FIRST}}/{{SECOND}}").unwrap(),
        vec!["FIRST"]
    );
    let environment_only = TemplateContext::capture([("HOST", "environment-b")], dynamic());
    assert_eq!(
        environment_only.resolve("{{HOST}}").unwrap(),
        "environment-b"
    );
    println!("PASS: request precedence, first duplicate wins, context replacement and names-only enumeration; no scripts or network execution");
}
