//! Isolated authoring and production-Turso restart acceptance; not a unit suite.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{PayloadEncoding, ProtocolDefinition, RequestDefinition, WebSocketDefinition},
        WorkspaceId,
    },
    websocket_payload as policy,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}

async fn qualify() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("missing storage executable")?);
    let root = PathBuf::from(args.next().ok_or("missing isolated artifact root")?);
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err(
            "Usage: websocket_payloads STORAGED ARTIFACTS".into(),
        );
    }
    let directory = root.join(format!("websocket-payloads-{}", WorkspaceId::new()));
    std::fs::create_dir_all(&directory)?;
    qualify_files(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "WebSocket bytes".into()).await?;
    let mut saved = Vec::new();
    for (kind, encoding, input, code) in [
        (
            "Text",
            PayloadEncoding::Json,
            "{ \"id\":9007199254740993 }",
            1000,
        ),
        ("Binary", PayloadEncoding::Hex, "00 ff 80 0a", 1000),
        ("Ping", PayloadEncoding::Hex, "00 ff", 1000),
        ("Pong", PayloadEncoding::Hex, "80", 1000),
        ("Close", PayloadEncoding::Text, "going away", 1001),
        ("Binary", PayloadEncoding::Hex, "", 1000),
    ] {
        let payload = policy::prepare(kind, encoding, input, code)?;
        match kind {
            "Binary" if !input.is_empty() => {
                assert!(policy::wire_bytes(&payload).as_ref() == [0, 255, 128, 10])
            }
            "Close" => assert!(policy::wire_bytes(&payload).as_ref() == b"\x03\xe9going away"),
            _ => assert!(policy::wire_bytes(&payload).as_ref() == policy::bytes(&payload)),
        }
        let definition = WebSocketDefinition {
            payload,
            payload_encoding: encoding,
            ..Default::default()
        };
        let id = workspace
            .create_definition(RequestDefinition::new(
                kind,
                ProtocolDefinition::Websocket(definition.clone()),
            ))
            .await?;
        workspace.save_request(id, None).await?;
        saved.push((id, definition));
    }
    let id = workspace.workspace_id();
    owner.close().await;
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace = DesktopWorkspace::load(id, Arc::new(owner.clone())).await?;
    for (id, expected) in saved {
        let ProtocolDefinition::Websocket(input) =
            workspace.opened_request(id)?.definition.protocol
        else {
            unreachable!()
        };
        assert!(input == expected);
        let (encoding, editor) = policy::hydrate(&input);
        assert!(
            policy::prepare(
                policy::frame(&input.payload),
                encoding,
                &editor,
                policy::close_code(&input.payload)
            )? == expected.payload
        );
    }
    assert!(policy::prepare("Text", PayloadEncoding::Json, "", 1000).is_err());
    assert!(policy::prepare("Binary", PayloadEncoding::Hex, "zz", 1000).is_err());
    assert!(policy::prepare("Binary", PayloadEncoding::Text, "00ff", 1000).is_err());
    assert!(policy::prepare("Ping", PayloadEncoding::Hex, &"ff ".repeat(126), 1000).is_err());
    assert!(policy::prepare("Close", PayloadEncoding::Text, &"x".repeat(124), 1000).is_err());
    assert!(policy::prepare("Close", PayloadEncoding::Text, "", 1005).is_err());
    owner.close().await;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: exact binary/JSON/empty/control-frame authoring, bounded files and production Turso restart\n",
    )?;
    println!("PASS: WebSocket payloads {}", directory.display());
    Ok(())
}

fn qualify_files(directory: &std::path::Path) -> Result<()> {
    use rustman_application::payloads;
    let path = directory.join("binary-payload.bin");
    std::fs::write(&path, [0, 255, 128, 10])?;
    let raw = payloads::read_file_with_limit(&path, 65536)?;
    assert!(payloads::file_input(PayloadEncoding::Text, raw.clone()).is_err());
    let input = payloads::file_input(PayloadEncoding::Hex, raw)?;
    assert!(
        policy::bytes(&policy::prepare(
            "Binary",
            PayloadEncoding::Hex,
            &input,
            1000
        )?) == [0, 255, 128, 10]
    );
    let empty = directory.join("empty.bin");
    std::fs::write(&empty, [])?;
    assert!(payloads::read_file(&empty)?.is_empty());
    assert!(payloads::file_input(PayloadEncoding::Json, Vec::new()).is_err());
    let large = directory.join("large.bin");
    std::fs::write(&large, vec![0; 65537])?;
    assert!(payloads::read_file_with_limit(&large, 65536).is_err());
    assert!(payloads::read_file(&large)?.len() == 65537);
    std::fs::write(&large, vec![0; payloads::MAX_PAYLOAD_BYTES + 1])?;
    assert!(payloads::read_file(&large).is_err());
    assert!(payloads::read_file(directory).is_err());
    assert!(payloads::read_file_with_limit(&path, 0).is_err());
    Ok(())
}
