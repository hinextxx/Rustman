//! Standalone bounded-policy acceptance; no requests, Runner or persistent data.
use rustman_application::response_comparison::ResponseBaseline;

fn main() {
    let mut body = vec!["first".into(), "temperature: 21".into()];
    let baseline = ResponseBaseline::capture(
        200,
        &[("content-type".into(), "text/plain".into())],
        &body,
        true,
    )
    .unwrap();
    body[1] = "temperature: 22".into();
    let current = ResponseBaseline::capture(202, &[], &body, true).unwrap();
    let diff = baseline.compare(&current);
    assert!(
        diff.contains("Status: 200 -> 202")
            && diff.contains("-temperature: 21")
            && diff.contains("+temperature: 22")
    );
    let empty = ResponseBaseline::capture(204, &[], &[], true).unwrap();
    assert!(empty.compare(&empty).contains("Unchanged"));
    assert!(ResponseBaseline::capture(0, &[], &[], true).is_err());
    assert!(ResponseBaseline::capture(200, &[], &["x".repeat(65537)], true).is_err());
    assert!(ResponseBaseline::capture(200, &[], &vec![String::new(); 2001], true).is_err());
    assert!(ResponseBaseline::capture(200, &[], &[], false).is_err());
    let opaque =
        ResponseBaseline::capture(200, &[], &["not JSON { \u{03b4}".into()], true).unwrap();
    assert!(empty.compare(&opaque).contains("not JSON { \u{03b4}"));
    let start = std::time::Instant::now();
    let large = (0..2000)
        .map(|i| format!("{i:04} {}", "a".repeat(24)))
        .collect::<Vec<_>>();
    let changed = large
        .iter()
        .rev()
        .map(|line| line.replace('a', "b"))
        .collect::<Vec<_>>();
    let large = ResponseBaseline::capture(200, &[], &large, true).unwrap();
    let changed = ResponseBaseline::capture(200, &[], &changed, true).unwrap();
    let mut largest_output = 0;
    for _ in 0..30 {
        let output = large.compare(&changed);
        largest_output = largest_output.max(output.len());
        assert!(output.len() < 200_000);
    }
    println!("Thirty 2000-line comparisons: {:?}; largest output {largest_output} bytes (not a process-memory measurement)", start.elapsed());
    println!(
        "Frozen baseline, independent status/headers/body, empty and opaque UTF-8, size/retention guards passed"
    );
}
