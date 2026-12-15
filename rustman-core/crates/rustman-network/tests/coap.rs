#![cfg(feature = "coap")]
use rustman_application::coap::CoapService;
use rustman_network::coap::CoapClient;
use rustman_protocol_api::coap::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

async fn fixture(payload: &str) -> (SimulatorManager, SimulatorInstance) {
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Coap);
    let SimulatorConfig::Coap(config) = &mut profile.config else {
        unreachable!()
    };
    config.resources[0].payload = payload.into();
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .unwrap()
    else {
        panic!("expected service")
    };
    (manager, instance)
}

fn get(url: &str) -> CoapRequest {
    CoapRequest {
        url: url.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn coap_observe_receives_changes_and_cancels_before_shutdown() {
    let (manager, instance) = fixture("initial").await;
    let service = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()));
    let request = get(&instance.endpoints[0].uri);
    let token = CancellationToken::new();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let observing = service.clone();
    let observing_request = request.clone();
    let observing_token = token.clone();
    let job = tokio::spawn(async move {
        observing
            .observe(observing_request, observing_token, tx)
            .await
    });
    let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.payload, b"initial");
    service
        .exchange(
            CoapRequest {
                method: CoapMethod::Put,
                payload: b"updated".to_vec(),
                ..request
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let second = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.payload, b"updated");
    token.cancel();
    let error = tokio::time::timeout(Duration::from_secs(2), job)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("cancelled"), "{error}");
    service.shutdown().await;
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
    UdpSocket::bind(instance.bound_address).await.unwrap();
}

#[tokio::test]
async fn coap_observe_rejects_large_local_resource_and_closed_consumer() {
    let (manager, instance) = fixture(&"x".repeat(1025)).await;
    let service = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()));
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    assert!(tokio::time::timeout(
        Duration::from_secs(2),
        service.observe(
            get(&instance.endpoints[0].uri),
            CancellationToken::new(),
            tx
        )
    )
    .await
    .unwrap()
    .is_err());
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
    let (manager, instance) = fixture("small").await;
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    drop(rx);
    assert!(tokio::time::timeout(
        Duration::from_secs(2),
        service.observe(
            get(&instance.endpoints[0].uri),
            CancellationToken::new(),
            tx
        )
    )
    .await
    .unwrap()
    .is_err());
    service.shutdown().await;
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}

#[tokio::test]
async fn coap_observe_backpressure_terminates_instead_of_growing_a_queue() {
    let (manager, instance) = fixture("initial").await;
    let service = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()));
    let request = get(&instance.endpoints[0].uri);
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let observing = service.clone();
    let observing_request = request.clone();
    let job = tokio::spawn(async move {
        observing
            .observe(observing_request, CancellationToken::new(), tx)
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    for payload in ["first", "second"] {
        service
            .exchange(
                CoapRequest {
                    method: CoapMethod::Put,
                    payload: payload.as_bytes().to_vec(),
                    ..request.clone()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();
    }
    let error = tokio::time::timeout(Duration::from_secs(2), job)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("too slow"), "{error}");
    service.shutdown().await;
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}

#[tokio::test]
async fn coap_reset_restores_configured_resource_and_non_confirmable_get() {
    let (manager, instance) = fixture("initial").await;
    let service = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()));
    let request = CoapRequest {
        confirmable: false,
        ..get(&instance.endpoints[0].uri)
    };
    service
        .exchange(
            CoapRequest {
                method: CoapMethod::Put,
                payload: b"new".to_vec(),
                ..request.clone()
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
    manager
        .execute(SimulatorCommand::Reset {
            simulator_id: instance.id,
        })
        .await
        .unwrap();
    assert_eq!(
        service
            .exchange(request, CancellationToken::new())
            .await
            .unwrap()
            .payload,
        b"initial"
    );
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}

#[tokio::test]
async fn coap_get_mutation_not_found_and_shutdown() {
    let (manager, instance) = fixture("hello").await;
    let service = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()));
    let request = get(&instance.endpoints[0].uri);
    let response = service
        .exchange(request.clone(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(response.code, "2.05");
    assert_eq!(response.payload, b"hello");
    let response = service
        .exchange(
            CoapRequest {
                method: CoapMethod::Put,
                payload: b"changed".to_vec(),
                ..request.clone()
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(response.code, "2.04");
    assert_eq!(
        service
            .exchange(request, CancellationToken::new())
            .await
            .unwrap()
            .payload,
        b"changed"
    );
    assert_eq!(
        service
            .exchange(
                get(&format!("coap://{}/missing", instance.bound_address)),
                CancellationToken::new()
            )
            .await
            .unwrap()
            .code,
        "4.04"
    );
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
    UdpSocket::bind(instance.bound_address).await.unwrap();
}

#[tokio::test]
async fn coap_blockwise_get_and_put_use_library_assembly() {
    let large = "a".repeat(32 * 1024);
    let (manager, instance) = fixture(&large).await;
    let service = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()));
    let request = get(&instance.endpoints[0].uri);
    assert_eq!(
        service
            .exchange(request.clone(), CancellationToken::new())
            .await
            .unwrap()
            .payload,
        large.as_bytes()
    );
    let replacement = "b".repeat(48 * 1024);
    service
        .exchange(
            CoapRequest {
                method: CoapMethod::Put,
                payload: replacement.as_bytes().to_vec(),
                ..request.clone()
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .exchange(request, CancellationToken::new())
            .await
            .unwrap()
            .payload,
        replacement.as_bytes()
    );
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}

#[tokio::test]
async fn coap_cancel_and_timeout_release_udp_endpoint() {
    for cancel in [false, true] {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let request = CoapRequest {
            timeout_ms: 150,
            ..get(&format!("coap://{}/silent", server.local_addr().unwrap()))
        };
        let token = CancellationToken::new();
        let work_token = token.clone();
        let job = tokio::spawn(async move {
            CoapService::new(CoapClient::new(tokio::runtime::Handle::current()))
                .exchange(request, work_token)
                .await
        });
        let mut bytes = [0; 1500];
        let (_, peer) = tokio::time::timeout(Duration::from_secs(2), server.recv_from(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        if cancel {
            token.cancel();
        }
        let error = job.await.unwrap().unwrap_err().to_string();
        assert!(
            error.contains(if cancel { "cancelled" } else { "timed out" }),
            "{error}"
        );
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if UdpSocket::bind(peer).await.is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("transport released after cancellation");
    }
}

#[tokio::test]
async fn coap_rejects_malicious_block_offset_before_allocation() {
    use coap_lite::{
        block_handler::BlockValue, CoapOption, CoapResponse as WireResponse, Packet, ResponseType,
    };
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let request = get(&format!("coap://{}/bad", server.local_addr().unwrap()));
    let job = tokio::spawn(async move {
        let mut bytes = [0; 1500];
        let (length, peer) = server.recv_from(&mut bytes).await.unwrap();
        let packet = Packet::from_bytes(&bytes[..length]).unwrap();
        let mut response = WireResponse::new(&packet).unwrap();
        response.set_status(ResponseType::Content);
        response.message.add_option_as(
            CoapOption::Block2,
            BlockValue::new(1000, true, 1024).unwrap(),
        );
        response.message.payload = vec![0; 1024];
        server
            .send_to(&response.message.to_bytes().unwrap(), peer)
            .await
            .unwrap();
    });
    let error = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()))
        .exchange(request, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("64 KiB"), "{error}");
    job.await.unwrap();
}
