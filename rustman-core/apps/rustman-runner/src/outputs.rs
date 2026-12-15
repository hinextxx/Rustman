//! Independent report destinations share the existing private atomic publisher.
use super::*;
use rustman_application::runner::{reports::export_junit, RunReport};

fn normalized(path: &Path) -> Result<PathBuf, Failure> {
    if let Ok(path) = path.canonicalize() {
        return Ok(path);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent
        .canonicalize()
        .map_err(|_| Failure::input("Report directory is unavailable"))?;
    let name = path
        .file_name()
        .ok_or_else(|| Failure::input("Choose a report file"))?;
    Ok(parent.join(name))
}
pub(super) fn validate_distinct(json: Option<&Path>, xml: Option<&Path>) -> Result<(), Failure> {
    if let (Some(json), Some(xml)) = (json, xml) {
        if normalized(json)? == normalized(xml)? {
            return Err(Failure::input(
                "JSON and JUnit destinations must be different files",
            ));
        }
    }
    Ok(())
}
pub(super) async fn export_files(
    report: &RunReport,
    json: String,
    json_path: Option<&Path>,
    xml_path: Option<&Path>,
) -> Result<(), ()> {
    let json_result = if let Some(path) = json_path {
        rustman_infrastructure::export::write_export_file(path.to_owned(), json)
            .await
            .map_err(|_| ())
    } else {
        Ok(())
    };
    let xml_result = if let Some(path) = xml_path {
        match export_junit(report) {
            Ok(xml) => rustman_infrastructure::export::write_export_file(path.to_owned(), xml)
                .await
                .map_err(|_| ()),
            Err(_) => Err(()),
        }
    } else {
        Ok(())
    };
    if json_result.is_err() {
        eprintln!("JSON file export failed; canonical stdout and other outputs were attempted");
    }
    if xml_result.is_err() {
        eprintln!("JUnit file export failed; canonical stdout and other outputs were attempted");
    }
    json_result.and(xml_result)
}
