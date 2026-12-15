//! CI presentation of validated terminal summaries; no raw request or response data.
use super::{validate, RunReport, StorageError, MAX_ARCHIVE_BYTES};
use crate::runner::StepStatus;
use quick_xml::{
    events::{BytesDecl, Event},
    Writer,
};

fn xml_name(value: &str) -> String {
    // XML 1.0 character admission is distinct from entity escaping, owned by quick-xml.
    value
        .chars()
        .map(|c| match c {
            '\t'
            | '\n'
            | '\r'
            | '\u{20}'..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}' => c,
            _ => '\u{fffd}',
        })
        .collect()
}
fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

pub fn export_junit(report: &RunReport) -> Result<String, StorageError> {
    validate(report, report.workspace)?;
    let mut writer = Writer::new_with_indent(Vec::new(), b' ', 2);
    let write = |writer: &mut Writer<Vec<u8>>| -> std::io::Result<()> {
        writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
        let count = |status| report.results.iter().filter(|r| r.status == status).count();
        writer
            .create_element("testsuite")
            .with_attribute(("name", xml_name(&report.name).as_str()))
            .with_attribute(("tests", report.results.len().to_string().as_str()))
            .with_attribute(("failures", count(StepStatus::Failed).to_string().as_str()))
            .with_attribute(("errors", count(StepStatus::TimedOut).to_string().as_str()))
            .with_attribute((
                "skipped",
                (count(StepStatus::Canceled) + count(StepStatus::Skipped))
                    .to_string()
                    .as_str(),
            ))
            .with_attribute(("time", seconds(report.elapsed_ms).as_str()))
            .write_inner_content(|writer| {
                for step in &report.results {
                    let identity = step.dataset_row.map_or_else(
                        || format!("iteration {}", step.iteration),
                        |row| format!("row {row}, iteration {}", step.iteration),
                    );
                    let name = format!("{} [{identity}]", xml_name(&step.name));
                    writer
                        .create_element("testcase")
                        .with_attribute(("name", name.as_str()))
                        .with_attribute(("classname", step.protocol.label()))
                        .with_attribute(("time", seconds(step.elapsed_ms).as_str()))
                        .write_inner_content(|writer| {
                            let (tag, message) = match step.status {
                                StepStatus::Passed => return Ok(()),
                                StepStatus::Failed => ("failure", "Protocol or assertions failed"),
                                StepStatus::TimedOut => ("error", "Step deadline exceeded"),
                                StepStatus::Canceled => ("skipped", "Canceled by user"),
                                StepStatus::Skipped => ("skipped", "Not executed"),
                            };
                            writer
                                .create_element(tag)
                                .with_attribute(("message", message))
                                .write_empty()?;
                            Ok(())
                        })?;
                    if writer.get_ref().len() > MAX_ARCHIVE_BYTES {
                        return Err(std::io::Error::other("JUnit report exceeds 2 MiB"));
                    }
                }
                Ok(())
            })?;
        Ok(())
    };
    write(&mut writer)
        .map_err(|_| StorageError::InvalidInput("Could not encode bounded JUnit report".into()))?;
    let bytes = writer.into_inner();
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(StorageError::InvalidInput(
            "JUnit report exceeds 2 MiB".into(),
        ));
    }
    String::from_utf8(bytes).map_err(|_| StorageError::InvalidDocument)
}
