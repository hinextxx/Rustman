//! Real-peer explicit publication with application shutdown and persistent authoring.
use super::*;
use crate::draft;
use rustman_application::{
    domain::request::{
        PayloadEncoding, RedisDefinition, RedisPublicationDefinition, SocketEncoding,
    },
    environment::{DynamicValues, TemplateContext},
    redis::{prepare_publication, RedisPublishService, RedisServices},
};

fn empty_context() -> TemplateContext {
    TemplateContext::capture(
        std::iter::empty::<(&str, &str)>(),
        DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
    )
}

fn authored(endpoint: &str, payload: &str) -> RedisDefinition {
    RedisDefinition {
        endpoint: endpoint.into(),
        timeout_ms: "1500".into(),
        publication: Some(RedisPublicationDefinition {
            channel: "app:publish".into(),
            channel_encoding: SocketEncoding::Text,
            payload: payload.into(),
            payload_encoding: PayloadEncoding::Text,
        }),
        ..Default::default()
    }
}

async fn abandoned_handshake(drop_caller: bool) -> Result<(), Error> {
    let service = RedisPublishService::new(RedisPublishAdapter);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (accepted, observed) = tokio::sync::oneshot::channel();
    let socket = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let _ = accepted.send(());
        let mut bytes = Vec::new();
        tokio::time::timeout(DEADLINE, stream.read_to_end(&mut bytes)).await??;
        Ok::<_, Error>(())
    });
    let prepared = prepare_publication(
        &authored(&format!("redis://{address}/0"), "never admitted"),
        &empty_context(),
    )?;
    let owner = service.clone();
    let task = tokio::spawn(async move { owner.publish(prepared, CancellationToken::new()).await });
    observed.await?;
    if drop_caller {
        task.abort();
    }
    tokio::time::timeout(DEADLINE, service.shutdown()).await??;
    if drop_caller {
        assert!(matches!(task.await,Err(error) if error.is_cancelled()));
    } else {
        assert!(matches!(task.await?, Err(RedisError::Cancelled)));
    }
    socket.await??;
    service.shutdown().await?;
    Ok(())
}

pub(super) async fn qualify(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (peer, peer_driver) = fixture(endpoint, pid).await?;
    let services = RedisServices::new(RedisAdapter, RedisPubSubAdapter, RedisPublishAdapter, rustman_network::redis::RedisWriteAdapter);
    let (mut draft, context) = draft::qualify(&root, endpoint).await?;
    let mut checks = Vec::new();
    let (subscription, mut inbox) = services
        .subscriptions
        .subscribe_definition(&draft, &context, CancellationToken::new())
        .await?;
    let prepared = prepare_publication(&draft, &context)?;
    let original = prepared.scope();
    draft.endpoint = "redis://127.0.0.1:1/0".into();
    draft.publication.as_mut().unwrap().payload = "changed after preparation".into();
    let receipt = services
        .publications
        .publish(prepared, CancellationToken::new())
        .await?;
    assert!(receipt.scope == original);
    assert_eq!(
        receipt.outcome,
        RedisPublishOutcome::Confirmed { receivers: 1 }
    );
    let received = tokio::time::timeout(DEADLINE, inbox.recv())
        .await?
        .ok_or("Missing prepared publication")?;
    assert_eq!(received.payload, [0, 255, 13, 10]);
    assert_eq!(received.channel, b"app:pubsub\0\xff");
    subscription.unsubscribe(CancellationToken::new()).await?;
    record(&mut checks,"Real Turso valid/incomplete authoring and exchange retain no live results; prepared endpoint/channel/payload cannot be retargeted by later edits");

    let context = empty_context();
    let mut draft = authored(endpoint, " { \"exact\" : true }\r\n");
    draft.publication.as_mut().unwrap().payload_encoding = PayloadEncoding::Json;
    let mut receiver = exact(endpoint, b"app:publish").await?;
    let result = services
        .publications
        .publish(
            prepare_publication(&draft, &context)?,
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(
        result.outcome,
        RedisPublishOutcome::Confirmed { receivers: 1 }
    );
    assert_eq!(
        message(&mut receiver).await?.payload,
        draft.publication.as_ref().unwrap().payload.as_bytes()
    );
    draft.publication.as_mut().unwrap().payload = "{".into();
    assert!(draft.validate_for_save().is_ok());
    assert!(prepare_publication(&draft, &context).is_err());
    draft.publication.as_mut().unwrap().payload_encoding = PayloadEncoding::Hex;
    draft.publication.as_mut().unwrap().payload = "0ff?".into();
    assert!(prepare_publication(&draft, &context).is_err());
    draft.publication.as_mut().unwrap().payload_encoding = PayloadEncoding::Text;
    draft.publication.as_mut().unwrap().payload = "x".repeat(MAX_REDIS_REPLY_BYTES);
    assert!(prepare_publication(&draft, &context).is_err());
    draft.publication.as_mut().unwrap().payload = "{{missing}}".into();
    assert!(prepare_publication(&draft, &context).is_err());
    record(&mut checks,"Shared payload validation preserves JSON whitespace and exact bytes; unresolved, invalid and oversized publications are refused before I/O");

    for mode in ["cancel", "drop", "shutdown"] {
        let service = RedisPublishService::new(RedisPublishAdapter);
        let command = publication(b"app:publish", mode.as_bytes());
        let relay = Relay::new(endpoint, &command).await?;
        let prepared = prepare_publication(&authored(&relay.endpoint, mode), &context)?;
        let token = CancellationToken::new();
        let cancel = token.clone();
        let owner = service.clone();
        let task = tokio::spawn(async move { owner.publish(prepared, token).await });
        assert_eq!(message(&mut receiver).await?.payload, mode.as_bytes());
        match mode {
            "cancel" => {
                cancel.cancel();
                assert_eq!(
                    task.await??.outcome,
                    RedisPublishOutcome::Unconfirmed(RedisPublishUnconfirmed::Cancelled)
                );
            }
            "drop" => {
                task.abort();
                assert!(matches!(task.await,Err(error) if error.is_cancelled()));
            }
            _ => {
                service.shutdown().await?;
                assert_eq!(
                    task.await??.outcome,
                    RedisPublishOutcome::Unconfirmed(RedisPublishUnconfirmed::Cancelled)
                );
            }
        }
        service.shutdown().await?;
        relay.close().await?;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(receiver.messages.try_recv().is_err());
        assert!(matches!(
            service
                .publish(
                    prepare_publication(&authored(endpoint, "closed"), &context)?,
                    CancellationToken::new()
                )
                .await,
            Err(RedisError::Closed)
        ));
    }
    receiver.session.close().await?;
    record(&mut checks,"Delivered-but-unconfirmed application cancel, abandoned caller and terminal shutdown await exact socket cleanup and never replay");

    let token = CancellationToken::new();
    token.cancel();
    assert!(matches!(
        services
            .publications
            .publish(
                prepare_publication(&authored(endpoint, "pre-cancelled"), &context)?,
                token
            )
            .await,
        Err(RedisError::Cancelled)
    ));
    let read = services
        .reads
        .connect(config(endpoint, 1000), CancellationToken::new())
        .await?;
    let (sub, mut inbox) = services
        .subscriptions
        .subscribe(
            config(endpoint, 1000),
            RedisSubscriptionBinding::Exact(b"app:publish".to_vec()),
            CancellationToken::new(),
        )
        .await?;
    services.publications.shutdown().await?;
    assert_eq!(
        read.read(RedisRead::Ping, CancellationToken::new())
            .await?
            .reply,
        RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    assert_eq!(
        send(endpoint, b"app:publish", b"independent").await?,
        RedisPublishOutcome::Confirmed { receivers: 1 }
    );
    assert!(tokio::time::timeout(DEADLINE, inbox.recv())
        .await?
        .is_some());
    services.shutdown().await?;
    closed(sub.state()).await?;
    closed(read.state()).await?;
    assert_eq!(tokio::time::timeout(DEADLINE, inbox.recv()).await?, None);
    services.shutdown().await?;
    record(&mut checks,"Publication shutdown leaves independent reads/subscriptions alive; aggregate host shutdown drains all three owners");

    abandoned_handshake(true).await?;
    abandoned_handshake(false).await?;
    record(&mut checks,"Admission barrier includes both dropped and still-active callers during an unresponsive publication handshake");
    peer_driver.close().await;
    drop(peer);
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "checks":checks, "scope":"Owned publication application, independent capabilities and real Turso; not native GUI acceptance",
            "cleanup":"acknowledged", "replay":false, "durable_delivery":false
        }))?,
    )?;
    Ok(())
}
