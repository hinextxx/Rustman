//! Finite owned-adapter TLS/auth acceptance against disposable official loopback peers.
use std::{path::Path, time::Duration};

use anyhow::{ensure, Result};
use rustman_application::protocol::{matches_tls_scope, nats::*, nats_tls_origin, TlsClientConfig};
use rustman_network::nats::NatsAdapter;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

fn config(
    root: &Path,
    endpoint: &str,
    auth: &str,
    ca: &str,
    identity: Option<&str>,
) -> Result<NatsConfig> {
    let authentication = match auth {
        "none" => NatsAuthentication::None,
        "token" => NatsAuthentication::Token("rustman-disposable-token".to_string().into()),
        "wrong-token" => NatsAuthentication::Token("rejected-disposable-token".to_string().into()),
        "user" | "wrong-password" => NatsAuthentication::UserPassword {
            username: "rustman".to_string().into(),
            password: if auth == "user" {
                "disposable-password"
            } else {
                "rejected-password"
            }
            .to_string()
            .into(),
        },
        "nkey" | "wrong-nkey" => NatsAuthentication::NKey(
            std::fs::read_to_string(root.join(if auth == "nkey" {
                "user-seed"
            } else {
                "unregistered-seed"
            }))?
            .into(),
        ),
        "malformed-nkey" => NatsAuthentication::NKey("NOTAVALIDSEED".to_string().into()),
        _ => anyhow::bail!("Unknown fixture authentication"),
    };
    let tls = TlsClientConfig {
        origin: nats_tls_origin(endpoint).map_err(anyhow::Error::msg)?,
        ca_pem: Some(std::fs::read(root.join("tls").join(ca))?),
        client_certificate_pem: identity
            .map(|name| std::fs::read(root.join("tls").join(format!("{name}.pem"))))
            .transpose()?,
        client_key_pem: identity
            .map(|name| {
                std::fs::read(root.join("tls").join(format!("{name}-key.pem"))).map(Into::into)
            })
            .transpose()?,
    };
    Ok(NatsConfig {
        endpoint: endpoint.into(),
        timeout_ms: 2500,
        security: Some(NatsSecurity {
            tls,
            authentication,
        }),
    })
}

async fn reject(config: NatsConfig, expected: NatsError) -> Result<()> {
    match NatsAdapter.connect(config, CancellationToken::new()).await {
        Err(error) => ensure!(
            error == expected,
            "Expected {expected:?}, received {error:?}"
        ),
        Ok(connection) => {
            connection.session.close().await?;
            anyhow::bail!("Rejected security configuration unexpectedly connected");
        }
    }
    Ok(())
}

async fn roundtrip(config: NatsConfig) -> Result<()> {
    let mut connection = NatsAdapter
        .connect(config, CancellationToken::new())
        .await?;
    let result = async {
        let outcome = connection
            .session
            .execute(
                NatsCommand::Subscribe {
                    id: "secure".into(),
                    subject: "rustman.security.owned".into(),
                    queue_group: None,
                },
                CancellationToken::new(),
            )
            .await?;
        let NatsOutcome::Subscribed(subscription) = outcome else {
            anyhow::bail!("Missing exact subscription")
        };
        ensure!(
            connection
                .session
                .execute(
                    NatsCommand::Publish {
                        subject: "rustman.security.owned".into(),
                        reply: None,
                        payload: vec![0, 255, 65, 10],
                        headers: vec![
                            ("X-Trace".into(), "first".into()),
                            ("X-Trace".into(), "second".into())
                        ],
                    },
                    CancellationToken::new()
                )
                .await?
                == NatsOutcome::Published
        );
        let message = tokio::time::timeout(Duration::from_secs(3), connection.messages.recv())
            .await?
            .ok_or_else(|| anyhow::anyhow!("Secure message missing"))?;
        ensure!(message.payload == [0, 255, 65, 10]);
        ensure!(message.subscription == Some(subscription.clone()));
        ensure!(
            message.headers
                == [
                    ("X-Trace".into(), "first".into()),
                    ("X-Trace".into(), "second".into())
                ]
        );
        ensure!(
            connection
                .session
                .execute(
                    NatsCommand::Unsubscribe { subscription },
                    CancellationToken::new()
                )
                .await?
                == NatsOutcome::Unsubscribed
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    connection.session.close().await?;
    ensure!(matches!(
        *connection.session.state().borrow(),
        NatsState::Closed(_)
    ));
    result
}

#[tokio::main]
async fn main() -> Result<()> {
    let root = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("Missing fixture root"))?;
    let root = Path::new(&root).canonicalize()?;
    ensure!(root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?));
    let peers: Value = serde_json::from_slice(&std::fs::read(root.join("peers.json"))?)?;
    let endpoint = |label: &str| -> Result<String> {
        let raw = peers[label]["endpoint"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing owned peer"))?;
        let address: std::net::SocketAddr = raw
            .strip_prefix("nats://")
            .or_else(|| raw.strip_prefix("tls://"))
            .ok_or_else(|| anyhow::anyhow!("Unexpected peer scheme"))?
            .parse()?;
        ensure!(
            address.ip() == std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                && address.port() != 0
        );
        Ok(format!("tls://{address}"))
    };
    let mut checks = Vec::new();
    for (name, peer, auth, ca, identity, expected) in [
        (
            "Anonymous verified TLS",
            "anonymous",
            "none",
            "ca.pem",
            None,
            None,
        ),
        ("Token verified TLS", "token", "token", "ca.pem", None, None),
        (
            "User/password verified TLS",
            "user",
            "user",
            "ca.pem",
            None,
            None,
        ),
        (
            "Mutual TLS plus password",
            "mtls",
            "user",
            "ca.pem",
            Some("client"),
            None,
        ),
        ("NKey nonce signature", "nkey", "nkey", "ca.pem", None, None),
        (
            "Wrong token",
            "token",
            "wrong-token",
            "ca.pem",
            None,
            Some(NatsError::Authentication),
        ),
        (
            "Missing token",
            "token",
            "none",
            "ca.pem",
            None,
            Some(NatsError::Authentication),
        ),
        (
            "Wrong password",
            "user",
            "wrong-password",
            "ca.pem",
            None,
            Some(NatsError::Authentication),
        ),
        (
            "Unregistered NKey",
            "nkey",
            "wrong-nkey",
            "ca.pem",
            None,
            Some(NatsError::Authentication),
        ),
        (
            "Malformed NKey",
            "nkey",
            "malformed-nkey",
            "ca.pem",
            None,
            Some(NatsError::Authentication),
        ),
        (
            "Untrusted CA",
            "token",
            "token",
            "other-ca.pem",
            None,
            Some(NatsError::Transport),
        ),
        (
            "Wrong hostname",
            "wrong-host",
            "token",
            "ca.pem",
            None,
            Some(NatsError::Transport),
        ),
        (
            "Expired server certificate",
            "expired",
            "token",
            "ca.pem",
            None,
            Some(NatsError::Transport),
        ),
        (
            "Missing client certificate",
            "mtls",
            "user",
            "ca.pem",
            None,
            Some(NatsError::Transport),
        ),
        (
            "Untrusted client certificate",
            "mtls",
            "user",
            "ca.pem",
            Some("wrong-client"),
            Some(NatsError::Transport),
        ),
        (
            "Required TLS rejects plaintext peer",
            "plain",
            "token",
            "ca.pem",
            None,
            Some(NatsError::Transport),
        ),
    ] {
        let input = config(&root, &endpoint(peer)?, auth, ca, identity)?;
        let debug = format!("{input:?} {:?}", input.security);
        for secret in [
            "disposable",
            "PRIVATE KEY",
            "CERTIFICATE",
            "tls://",
            &std::fs::read_to_string(root.join("user-seed"))?,
        ] {
            ensure!(!debug.contains(secret));
        }
        if let Some(error) = expected {
            reject(input, error).await?;
        } else {
            roundtrip(input).await?;
        }
        checks.push(name);
    }

    let good = config(&root, &endpoint("token")?, "token", "ca.pem", None)?;
    for changed in [
        good.endpoint.replace("tls:", "nats:"),
        good.endpoint.replace("127.0.0.1", "127.0.0.2"),
        good.endpoint.replace("127.0.0.1", "localhost"),
        format!("{}/path", good.endpoint),
        format!("{}?token=disposable", good.endpoint),
        good.endpoint.replace("127.0.0.1", "user:secret@127.0.0.1"),
        "tls://127.0.0.1:0".into(),
    ] {
        let input = NatsConfig {
            endpoint: changed,
            ..good.clone()
        };
        ensure!(matches!(input.validate(), Err(NatsError::Invalid(_))));
    }
    let mut input = good.clone();
    input.security = None;
    ensure!(matches!(input.validate(), Err(NatsError::Invalid(_))));
    let mut input = good.clone();
    input.security.as_mut().unwrap().tls.ca_pem = None;
    ensure!(matches!(input.validate(), Err(NatsError::Invalid(_))));
    for scope in [
        "https://127.0.0.1:4222",
        "tcps://127.0.0.1:4222",
        "mqtts://127.0.0.1:4222",
        "tls://127.0.0.1:4223",
    ] {
        ensure!(!matches_tls_scope(scope, "tls://127.0.0.1:4222"));
    }
    ensure!(matches_tls_scope("tls://[::1]:4222", "tls://[::1]:4222"));
    ensure!(nats_tls_origin("tls://[::1]:4222").ok().as_deref() == Some("tls://[::1]:4222"));
    checks
        .push("Exact TLS origin, explicit CA, no credentials on plaintext, no inline auth or DNS");

    for mutation in 0..5 {
        let mut input = good.clone();
        let tls = &mut input.security.as_mut().unwrap().tls;
        match mutation {
            0 => tls.ca_pem = Some(b"not PEM".to_vec()),
            1 => tls.ca_pem = Some(vec![b'A'; 262_145]),
            2 => tls.client_certificate_pem = Some(std::fs::read(root.join("tls/client.pem"))?),
            3 => tls.client_key_pem = Some(std::fs::read(root.join("tls/client-key.pem"))?.into()),
            _ => {
                tls.client_certificate_pem = Some(std::fs::read(root.join("tls/client.pem"))?);
                tls.client_key_pem =
                    Some(std::fs::read(root.join("tls/wrong-client-key.pem"))?.into());
            }
        }
        let result = NatsAdapter.connect(input, CancellationToken::new()).await;
        ensure!(matches!(result, Err(NatsError::Invalid(_))));
    }
    checks.push(
        "Malformed/oversized trust and incomplete/mismatched identity rejected before network work",
    );

    // More rejected sessions than the global limit must release every permit and runtime.
    for _ in 0..=MAX_NATS_SESSIONS {
        reject(
            config(&root, &endpoint("token")?, "wrong-token", "ca.pem", None)?,
            NatsError::Authentication,
        )
        .await?;
    }
    roundtrip(good.clone()).await?;
    checks.push(
        "Repeated authentication rejection releases session capacity and permits explicit recovery",
    );

    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let mut pending = config(
        &root,
        &format!("tls://{}", silent.local_addr()?),
        "token",
        "ca.pem",
        None,
    )?;
    pending.timeout_ms = 30_000;
    let cancellation = CancellationToken::new();
    let cancelled = cancellation.clone();
    let task = tokio::spawn(async move { NatsAdapter.connect(pending, cancelled).await });
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), silent.accept()).await??;
    cancellation.cancel();
    ensure!(matches!(task.await?, Err(NatsError::Cancelled)));
    use tokio::io::AsyncReadExt;
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), socket.read_to_end(&mut bytes)).await??;
    ensure!(
        bytes.is_empty(),
        "Credentials were sent before TLS or peer INFO"
    );
    drop(socket);
    drop(silent);
    checks.push("Cancelling an admitted secure handshake acknowledges runtime destruction without sending credentials");
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "status":"passed", "checks":checks,
            "scope":"Owned secure NATS adapter, not native GUI, persisted credentials, DNS, rotation or JetStream"
        }))?,
    )?;
    Ok(())
}
