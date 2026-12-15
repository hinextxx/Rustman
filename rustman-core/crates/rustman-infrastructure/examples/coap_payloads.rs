//! Isolated exact-byte CoAP authoring and production-Turso restart acceptance.
use rustman_application::{
    coap::{hydrate_payload, prepare_payload},
    desktop_workspace::DesktopWorkspace,
    domain::{
        WorkspaceId,
        request::{CoapDefinition, PayloadEncoding, ProtocolDefinition, RequestDefinition},
    },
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
        return Err("Usage: coap_payloads STORAGED ARTIFACTS".into());
    }
    let directory = root.join(format!("coap-payloads-{}", WorkspaceId::new()));
    std::fs::create_dir_all(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "CoAP bytes".into()).await?;
    let mut saved = Vec::new();
    for (name, encoding, bytes) in [
        ("Binary", PayloadEncoding::Hex, vec![0, 255, 128, 10]),
        (
            "Exact JSON",
            PayloadEncoding::Json,
            b"{\"id\":9007199254740993,\"n\":1e400}".to_vec(),
        ),
        ("Empty", PayloadEncoding::Text, Vec::new()),
        ("Invalid text hint", PayloadEncoding::Text, vec![255, 0]),
    ] {
        let definition = CoapDefinition {
            payload: bytes.clone(),
            payload_encoding: encoding,
            content_format: Some(42),
            ..Default::default()
        };
        let request = workspace
            .create_definition(RequestDefinition::new(
                name,
                ProtocolDefinition::Coap(definition),
            ))
            .await?;
        workspace.save_request(request, None).await?;
        saved.push((request, encoding, bytes));
    }
    let id = workspace.workspace_id();
    owner.close().await;
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace = DesktopWorkspace::load(id, Arc::new(owner.clone())).await?;
    for (request, hint, expected) in saved {
        let opened = workspace.opened_request(request)?;
        let ProtocolDefinition::Coap(input) = opened.definition.protocol else {
            unreachable!()
        };
        assert_eq!(input.payload, expected);
        assert_eq!(input.payload_encoding, hint);
        assert_eq!(input.content_format, Some(42));
        let (encoding, editor) = hydrate_payload(&input.payload, input.payload_encoding);
        assert_eq!(prepare_payload(encoding, &editor)?, expected);
    }
    assert!(prepare_payload(PayloadEncoding::Hex, "zz").is_err());
    assert!(prepare_payload(PayloadEncoding::Json, "").is_err());
    assert!(prepare_payload(PayloadEncoding::Text, &"x".repeat(65537)).is_err());
    assert_eq!(rustman_application::payloads::authoring_status(PayloadEncoding::Json, "", 65536), "Enter JSON payload");
    assert_eq!(rustman_application::payloads::authoring_status(PayloadEncoding::Hex, "", 65536), "Empty payload (0 B)");
    assert!(rustman_application::payloads::authoring_status(PayloadEncoding::Hex, "zz", 65536).contains("Hex"));
    assert!(rustman_application::payloads::authoring_status(PayloadEncoding::Text, &"x".repeat(65537), 65536).contains("exceeds"));
    let (encoding, editor) = hydrate_payload(&[255], PayloadEncoding::Json);
    assert_eq!(encoding, PayloadEncoding::Hex);
    assert_eq!(prepare_payload(encoding, &editor)?, [255]);
    use rustman_application::{coap::inspection::RetainedResponse, protocol::coap::CoapResponse};
    for bytes in [
        vec![0, 255, 128, 10],
        Vec::new(),
        b"{\"id\":9007199254740993}".to_vec(),
        vec![b'x'; 65536],
    ] {
        let retained = RetainedResponse::new(CoapResponse {
            code: "2.05".into(),
            payload: bytes.clone(),
            elapsed_ms: 1,
            options: vec![(12, vec![42])],
        });
        assert_eq!(retained.response.payload, bytes);
        if bytes == [0, 255, 128, 10] {
            assert!(retained.text.is_none() && !retained.json);
        }
        if bytes.is_empty() {
            assert_eq!(retained.preview(0), "Empty payload (0 B)");
        }
        if bytes.starts_with(b"{") {
            assert!(retained.json);
            assert_eq!(retained.preview(2).as_bytes(), bytes);
        }
        if bytes.len() == 65536 {
            assert!(retained.limited && retained.preview(0).len() == 32768);
        }
        let path = directory.join(format!("response-{}.bin", bytes.len()));
        std::fs::write(&path, &retained.response.payload)?;
        assert_eq!(std::fs::read(path)?, bytes);
    }
    owner.close().await;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: exact binary/JSON/empty persistence, strict authoring, fallback hints, unchanged Content-Format, production Turso restart\n",
    )?;
    println!("PASS: CoAP payloads {}", directory.display());
    Ok(())
}
