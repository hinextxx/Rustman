use super::*;
use crate::gui::catalog_notes::{Command, NoteRevision, Notes, Update};
use rustman_application::domain::catalog::Member;

impl NativeGuiController {
    pub(super) async fn catalog_notes(&mut self, command: Command) -> Result<(), String> {
        let result = async {
            if command.workspace != self.workspace.workspace_id() {
                return Err("Workspace changed; reopen notes".into());
            }
            match command.target {
                Member::Request { id } => {
                    if let Some((revision, text)) = command.replacement {
                        let NoteRevision::Request(revision) = revision else {
                            return Err("Notes revision belongs to another target".into());
                        };
                        self.workspace
                            .edit_request_notes(id, revision, text)
                            .await
                            .map_err(storage)?;
                        self.tx
                            .send(GuiUpdate::RequestDirty {
                                request_id: id.to_string(),
                                is_dirty: true,
                            })
                            .await
                            .map_err(|_| "The GUI is unavailable")?;
                    } else if self.workspace.opened_request(id).is_err() {
                        self.workspace.open_request(id).await.map_err(storage)?;
                    }
                    let opened = self.workspace.opened_request(id).map_err(storage)?;
                    Ok(Notes {
                        revision: NoteRevision::Request(opened.edit_revision),
                        name: opened.definition.name,
                        text: self
                            .workspace
                            .request_authoring(id)
                            .map_err(storage)?
                            .notes()
                            .to_owned(),
                    })
                }
                Member::Collection { id } => {
                    let repository = self.workspace.collection_notes();
                    let notes = if let Some((revision, text)) = command.replacement {
                        let NoteRevision::Collection(revision) = revision else {
                            return Err("Notes revision belongs to another target".into());
                        };
                        repository.save(id, revision, text).await
                    } else {
                        repository.load(id).await
                    }
                    .map_err(storage)?;
                    let projection = self
                        .workspace
                        .navigation_projection()
                        .await
                        .map_err(storage)?;
                    let name = projection
                        .workspace
                        .collections
                        .iter()
                        .find(|collection| collection.value.id == id)
                        .ok_or("The collection is unavailable")?
                        .value
                        .name
                        .clone();
                    Ok(Notes {
                        revision: NoteRevision::Collection(notes.revision),
                        name,
                        text: notes.text,
                    })
                }
            }
        }
        .await;
        self.tx
            .send(GuiUpdate::CatalogNotes(Update {
                operation: command.operation,
                result,
            }))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
}
