use super::*;
use crate::gui::response_captures::{Action, Command, ResultData, Update};

impl NativeGuiController {
    pub(super) async fn response_captures(&mut self, command: Command) -> Result<(), String> {
        let result = async {
            if command.workspace != self.workspace.workspace_id() {
                return Err("Workspace changed; reopen saved captures".into());
            }
            let repository = self.workspace.response_captures();
            match command.action {
                Action::List => repository.list().await.map(ResultData::Index),
                Action::Delete { expected, id } => {
                    repository.delete(expected, id).await.map(ResultData::Index)
                }
                Action::Save { expected, capture } => repository
                    .save(expected, &capture)
                    .await
                    .map(ResultData::Index),
                Action::Inspect(id) => repository
                    .get(id)
                    .await
                    .map(|capture| ResultData::Capture(Arc::new(capture))),
            }
            .map_err(storage)
        }
        .await;
        self.tx
            .send(GuiUpdate::ResponseCaptures(Update {
                operation: command.operation,
                result,
            }))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
}
