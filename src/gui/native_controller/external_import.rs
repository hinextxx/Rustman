use super::*;
use crate::gui::external_import::{Command, Failure, Report, Source, Update};
use rustman_application::{
    exchange::ConflictPolicy,
    import::review::{self, Diagnostic, Format, Payload, Severity},
};

impl NativeGuiController {
    pub(super) async fn external_import(&mut self, command: Command) -> Result<(), String> {
        let update = match command {
            Command::ExploreCatalog { operation, workspace, source, format } => {
                self.pending_external_import = None;
                let result = if workspace != self.workspace.workspace_id() {
                    Err("Workspace changed; reopen Import".into())
                } else {
                    blocking_import(move || {
                        let [(_, input)] = source.files.as_slice() else { return Err("Choose one source document".into()); };
                        rustman_application::import::catalog::Catalog::parse(input, format)
                            .map(std::sync::Arc::new).map_err(str::to_owned)
                    }).await
                };
                Update::Explored { operation, result }
            }
            Command::InspectEntry { operation, workspace, catalog, index } => {
                let result = if workspace != self.workspace.workspace_id() {
                    Err("Workspace changed; reopen Import".into())
                } else {
                    blocking_import(move || catalog.inspect(index).map_err(str::to_owned)).await
                };
                Update::Inspected { operation, index, result }
            }
            Command::Load {
                operation,
                workspace,
                path,
                format,
            } => {
                self.pending_external_import = None;
                let result = if workspace != self.workspace.workspace_id() {
                    Err("Workspace changed; reopen Import".into())
                } else {
                    blocking_import(move || load_source(&path, format)).await
                };
                Update::Loaded { operation, result }
            }
            Command::Preview {
                operation,
                workspace,
                source,
                format,
                as_copies,
                selection,
            } => {
                self.pending_external_import = None;
                let mut report = Report {
                    preview: None,
                    diagnostics: Vec::new(),
                    error: None,
                };
                let result = async {
                    if workspace != self.workspace.workspace_id() { return Err("Workspace changed; reopen Import".into()); }
                    if self.external_import_uncertain { return Err("Reload the workspace to resolve an uncertain import before reviewing another".into()); }
                    let review = blocking_import(move || {
                        match selection {
                            Some(selection) if format == selection.catalog.format() => selection.catalog.review(&selection.selected).map_err(str::to_owned),
                            Some(_) => Err("Selection does not match the import format".into()),
                            None => Ok(review_source(source, format)),
                        }
                    }).await?;
                    report.diagnostics = review.diagnostics;
                    let Some(payload) = review.payload else { return Ok(()); };
                    let policy = if as_copies { ConflictPolicy::ImportAsCopies } else { ConflictPolicy::Reject };
                    let plan = match payload {
                        Payload::Collection(bundle) => self.workspace.prepare_external_collection_import(bundle, policy).await,
                        Payload::Environment(environment) => self.workspace.prepare_external_environment_import(environment, policy).await,
                    }.map_err(preview_error)?;
                    report.preview = Some(plan.preview().clone());
                    self.pending_external_import = Some((operation, plan));
                    Ok::<_, String>(())
                }.await;
                report.error = result.err();
                Update::Reviewed { operation, report }
            }
            Command::Apply {
                operation,
                workspace,
            } => {
                let result = async {
                    if workspace != self.workspace.workspace_id() { return Err(Failure { message: "Workspace changed; reopen Import".into(), reload_required: false }); }
                    if self.pending_external_import.as_ref().is_none_or(|(id, _)| *id != operation) {
                        return Err(Failure { message: "Import review expired; review again".into(), reload_required: false });
                    }
                    let (_, plan) = self.pending_external_import.take().expect("checked plan");
                    let receipt = self.workspace.apply_external_import(plan).await.map_err(|error| {
                        let reload_required = !matches!(error, StorageError::Conflict | StorageError::Busy | StorageError::InvalidInput(_));
                        self.external_import_uncertain = reload_required;
                        Failure { message: if reload_required {
                            "Import acknowledgment is uncertain. Close this dialog and reload the workspace before importing again.".into()
                        } else { "Import was not committed: the workspace changed or storage rejected the transaction. Review again.".into() }, reload_required }
                    })?;
                    if let Some(id) = receipt.root {
                        self.selection.collection_id = Some(id.to_string());
                        let _ = self.tx.send(GuiUpdate::CatalogItemChanged { item: rustman_application::domain::catalog::Member::Collection { id } }).await;
                    }
                    Ok(format!("Imported {} collection(s), {} request(s), {} environment(s). Nothing was sent; the active environment is unchanged.", receipt.preview.collections, receipt.preview.requests, receipt.preview.environments))
                }.await;
                Update::Applied { operation, result }
            }
            Command::Cancel { operation } => {
                if self
                    .pending_external_import
                    .as_ref()
                    .is_some_and(|(id, _)| *id == operation)
                {
                    self.pending_external_import = None;
                }
                return Ok(());
            }
        };
        self.tx
            .send(GuiUpdate::ExternalImport(update))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
}

fn preview_error(error: StorageError) -> String {
    match error {
        StorageError::Conflict => "Workspace changed; review again".into(),
        StorageError::InvalidInput(_) => "Import cannot be planned. Check name conflicts (or enable Import as copies), valid names/keys, and the 1024-record / 4 MiB transaction limits.".into(),
        _ => "Storage cannot prepare this import. No import was committed; resolve workspace storage before trying again.".into(),
    }
}

fn load_source(path: &Path, format: Format) -> Result<Source, String> {
    let limit = rustman_application::import::ImportLimits::default().max_input_bytes;
    let metadata =
        std::fs::symlink_metadata(path).map_err(|_| "Could not inspect the selected source")?;
    let paths = if metadata.is_dir() && format == Format::Curl {
        let mut paths = Vec::new();
        for (index, entry) in walkdir::WalkDir::new(path)
            .follow_links(false)
            .max_depth(32)
            .into_iter()
            .enumerate()
        {
            if index >= 10000 {
                return Err("cURL folder contains too many entries".into());
            }
            let entry = entry.map_err(|_| "Could not read the entire cURL folder")?;
            if entry.file_type().is_symlink() {
                return Err("Symlink entries are not imported; select regular files".into());
            }
            if entry.depth() == 32 && entry.file_type().is_dir() {
                return Err("cURL folder depth exceeds 31 levels".into());
            }
            if entry.file_type().is_file() {
                paths.push(entry.into_path());
            } else if !entry.file_type().is_dir() {
                return Err("Import source must contain only regular files".into());
            }
            if paths.len() > 256 {
                return Err("Import at most 256 cURL files at once".into());
            }
        }
        paths.sort();
        paths
    } else if metadata.is_file() {
        vec![path.to_owned()]
    } else {
        return Err("Select a regular UTF-8 file, or a cURL folder".into());
    };
    let mut files = Vec::new();
    let mut remaining = limit;
    for path in paths {
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|_| "Could not inspect source file")?;
        if !metadata.is_file() || metadata.len() > remaining as u64 {
            return Err("Source must be regular UTF-8 files totaling at most 16 MiB".into());
        }
        let text = read_import_text(&path, remaining)
            .map_err(|_| "Could not read source as bounded UTF-8 text")?;
        remaining -= text.len();
        files.push((
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported request")
                .to_owned(),
            text,
        ));
    }
    if files.is_empty() {
        return Err("No source files were found".into());
    }
    Ok(Source { files })
}

fn review_source(source: Source, format: Format) -> review::Review {
    let mut result = review::Review {
        payload: None,
        diagnostics: Vec::new(),
    };
    if source.files.is_empty()
        || source.files.len() > 256
        || (format != Format::Curl && source.files.len() != 1)
        || source.files.iter().map(|(_, t)| t.len()).sum::<usize>() > 16 * 1024 * 1024
    {
        result.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            path: "/".into(),
            message: "Source count or size exceeds the import limit.",
        });
        return result;
    }
    let multiple = source.files.len() > 1;
    let mut bundle = rustman_application::import::ImportBundle {
        root: rustman_application::import::ImportCollection::new("Imported cURL"),
        warnings: Vec::new(),
    };
    for (index, (name, text)) in source.files.into_iter().enumerate() {
        let reviewed = review::review(&text, format, "Imported cURL", &name);
        for mut diagnostic in reviewed.diagnostics {
            if multiple {
                diagnostic.path = format!("/files/{index}{}", diagnostic.path);
            }
            if result.diagnostics.len() == 255 {
                result.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    path: "/".into(),
                    message: "Diagnostic limit exceeded; split the source.",
                });
                result.payload = None;
                return result;
            }
            result.diagnostics.push(diagnostic);
        }
        match reviewed.payload {
            Some(Payload::Collection(mut parsed)) if multiple => {
                bundle.root.requests.append(&mut parsed.root.requests)
            }
            payload if !multiple => result.payload = payload,
            _ => {}
        }
    }
    if multiple {
        result.payload = Some(Payload::Collection(bundle));
    }
    if result.blocked() {
        result.payload = None;
    }
    result
}
