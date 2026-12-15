//! Finite upstream TLS/auth qualification against disposable official loopback peers.
use async_nats::{ConnectOptions, Event};
use futures_util::StreamExt;
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use serde_json::json;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

type Error = Box<dyn std::error::Error + Send + Sync>;
const DEADLINE: Duration = Duration::from_secs(4);

fn tls(root: &Path, ca: &str, identity: Option<&str>) -> Result<rustls::ClientConfig, Error> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from_pem_file(root.join("tls").join(ca))?)?;
    let builder =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls_graviola::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots);
    Ok(match identity {
        Some(name) => builder.with_client_auth_cert(
            vec![CertificateDer::from_pem_file(
                root.join("tls").join(format!("{name}.pem")),
            )?],
            PrivateKeyDer::from_pem_file(root.join("tls").join(format!("{name}-key.pem")))?,
        )?,
        None => builder.with_no_client_auth(),
    })
}

fn options(
    root: &Path,
    auth: &str,
    ca: &str,
    identity: Option<&str>,
    closed: Arc<AtomicBool>,
) -> Result<ConnectOptions, Error> {
    let first = Arc::new(AtomicBool::new(true));
    let options = ConnectOptions::new()
        .name("Rustman finite TLS auth qualification")
        .tls_client_config(tls(root, ca, identity)?)
        .require_tls(true)
        .connection_timeout(DEADLINE)
        .request_timeout(Some(DEADLINE))
        .client_capacity(8)
        .subscription_capacity(4)
        .reconnect_to_server_callback(move |_, _| {
            let initial = first.swap(false, Ordering::AcqRel);
            async move {
                if initial {
                    None
                } else {
                    std::future::pending().await
                }
            }
        })
        .event_callback(move |event| {
            let closed = closed.clone();
            async move {
                if matches!(event, Event::Closed) {
                    closed.store(true, Ordering::Release);
                }
            }
        });
    Ok(match auth {
        "token" => options.token("rustman-disposable-token".into()),
        "wrong-token" => options.token("rejected-disposable-token".into()),
        "user" => options.user_and_password("rustman".into(), "disposable-password".into()),
        "wrong-password" => options.user_and_password("rustman".into(), "rejected-password".into()),
        "nkey" => options.nkey(std::fs::read_to_string(root.join("user-seed"))?),
        "wrong-nkey" => options.nkey(nkeys::KeyPair::new_user().seed()?),
        "none" => options,
        _ => return Err("Unknown fixture auth case".into()),
    })
}

async fn case(
    root: &Path,
    endpoint: &str,
    auth: &str,
    ca: &str,
    identity: Option<&str>,
    allowed: bool,
) -> Result<serde_json::Value, Error> {
    let closed = Arc::new(AtomicBool::new(false));
    let connected = tokio::time::timeout(
        DEADLINE + Duration::from_secs(1),
        options(root, auth, ca, identity, closed.clone())?.connect(endpoint),
    )
    .await?;
    match (allowed, connected) {
        (false, Err(error)) => {
            Ok(json!({"result":"rejected","category":format!("{:?}",error.kind())}))
        }
        (true, Err(error)) => Err(format!(
            "Expected authenticated TLS connection; got {:?}",
            error.kind()
        )
        .into()),
        (false, Ok(_)) => Err("Unsupported trust/auth case was accepted".into()),
        (true, Ok(client)) => {
            let mut subscription = client.subscribe("rustman.security.echo").await?;
            client.flush().await?;
            client
                .publish("rustman.security.echo", vec![0, 255, 65, 10].into())
                .await?;
            client.flush().await?;
            let message = tokio::time::timeout(DEADLINE, subscription.next())
                .await?
                .ok_or("No secure reply")?;
            assert_eq!(message.payload.as_ref(), [0, 255, 65, 10]);
            subscription.unsubscribe().await?;
            client.drain().await?;
            tokio::time::timeout(DEADLINE, async {
                while !closed.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await?;
            Ok(json!({"result":"exact binary roundtrip","drain":"Closed acknowledged"}))
        }
    }
}

fn main() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let root = Path::new(args.get(1).ok_or("Missing receipt directory")?);
    if !root
        .canonicalize()?
        .starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?)
    {
        return Err("Wrong fixture directory".into());
    }
    if args.get(2).map(String::as_str) == Some("--prepare") {
        let key = nkeys::KeyPair::new_user();
        std::fs::write(root.join("user-seed"), key.seed()?)?;
        std::fs::write(
            root.join("unregistered-seed"),
            nkeys::KeyPair::new_user().seed()?,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                root.join("user-seed"),
                std::fs::Permissions::from_mode(0o600),
            )?;
            std::fs::set_permissions(
                root.join("unregistered-seed"),
                std::fs::Permissions::from_mode(0o600),
            )?;
        }
        std::fs::write(root.join("user-public"), key.public_key())?;
        return Ok(());
    }
    let peers: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("peers.json"))?)?;
    let mut checks = Vec::new();
    for (name, peer, auth, ca, identity, allowed) in [
        (
            "token over verified TLS",
            "token",
            "token",
            "ca.pem",
            None,
            true,
        ),
        ("wrong token", "token", "wrong-token", "ca.pem", None, false),
        ("missing token", "token", "none", "ca.pem", None, false),
        (
            "untrusted server CA",
            "token",
            "token",
            "other-ca.pem",
            None,
            false,
        ),
        (
            "username/password over TLS",
            "user",
            "user",
            "ca.pem",
            None,
            true,
        ),
        (
            "wrong password",
            "user",
            "wrong-password",
            "ca.pem",
            None,
            false,
        ),
        (
            "mutual TLS plus password",
            "mtls",
            "user",
            "ca.pem",
            Some("client"),
            true,
        ),
        (
            "missing client certificate",
            "mtls",
            "user",
            "ca.pem",
            None,
            false,
        ),
        (
            "untrusted client certificate",
            "mtls",
            "user",
            "ca.pem",
            Some("wrong-client"),
            false,
        ),
        (
            "NKey challenge over TLS",
            "nkey",
            "nkey",
            "ca.pem",
            None,
            true,
        ),
        (
            "unregistered NKey",
            "nkey",
            "wrong-nkey",
            "ca.pem",
            None,
            false,
        ),
        (
            "wrong server hostname",
            "wrong-host",
            "token",
            "ca.pem",
            None,
            false,
        ),
        (
            "expired server certificate",
            "expired",
            "token",
            "ca.pem",
            None,
            false,
        ),
        (
            "required TLS refuses plaintext peer",
            "plain",
            "token",
            "ca.pem",
            None,
            false,
        ),
    ] {
        let endpoint = peers[peer]["endpoint"]
            .as_str()
            .ok_or("Missing fixture endpoint")?;
        if !(endpoint.starts_with("nats://127.0.0.1:") || endpoint.starts_with("tls://127.0.0.1:"))
        {
            return Err("Only IPv4 loopback fixture allowed".into());
        }
        // Upstream owns spawned tasks; one disposable runtime per case is explicitly drained/dropped.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let result = runtime.block_on(case(root, endpoint, auth, ca, identity, allowed));
        drop(runtime);
        match result {
            Ok(result) => {
                checks.push(json!({"case":name,"observation":result,"runtime":"dropped"}))
            }
            Err(error) => {
                std::fs::write(
                    root.join("wire.json"),
                    serde_json::to_vec_pretty(
                        &json!({"checks":checks,"failed_case":name,"error":error.to_string()}),
                    )?,
                )?;
                return Err(error);
            }
        }
    }
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "checks":checks,"provider":"explicit rustls-graviola","scope":"Upstream trust/auth qualification, not product security integration",
            "limitations":["JWT/operator credentials not qualified","No system CA installed or verification bypass","JetStream separate gate","No DNS, rotation or failover qualification"]
        }))?,
    )?;
    Ok(())
}
