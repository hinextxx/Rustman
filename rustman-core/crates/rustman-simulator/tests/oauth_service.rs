use rustman_network::HttpAdapter;
use rustman_protocol_api::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::Duration;
use tokio::sync::mpsc;

async fn request(
    method: HttpMethod,
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let mut adapter = HttpAdapter::default();
    let session = SessionId::new("oauth-fixture-test").unwrap();
    let (tx, mut rx) = mpsc::channel(32);
    adapter
        .connect(
            session.clone(),
            ProtocolConfig::Http(HttpConnectionConfig {
                tls: None,
                follow_redirects: false,
                timeout_ms: 3000,
                store_received_cookies: false,
                http_proxy: None,
                https_proxy: None,
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
                max_response_bytes: 1024 * 1024,
            }),
            tx.clone(),
        )
        .await
        .unwrap();
    adapter
        .execute(
            &session,
            ProtocolOperation::HttpRequest {
                method,
                url,
                headers,
                body: HttpBodyPayload::Bytes(body),
            },
            tx.clone(),
        )
        .await
        .unwrap();
    adapter.disconnect(&session, tx).await.unwrap();
    while let Some(event) = rx.recv().await {
        if let ProtocolEvent::ResponseReceived {
            status_code,
            headers,
            body,
            ..
        } = event
        {
            return (status_code, headers, body);
        }
    }
    panic!("missing HTTP response")
}

async fn form(base: &str, fields: &[(&str, &str)]) -> serde_json::Value {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields.iter().copied())
        .finish();
    let (_, _, bytes) = request(
        HttpMethod::Post,
        format!("{base}/token"),
        vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body.into_bytes(),
    )
    .await;
    serde_json::from_slice(&bytes).unwrap()
}

async fn start(config: OAuthServerConfig) -> (SimulatorManager, SimulatorInstance, String) {
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::OAuth);
    profile.config = SimulatorConfig::OAuth(Box::new(config));
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .unwrap()
    else {
        panic!("start")
    };
    let base = instance
        .endpoints
        .iter()
        .find(|e| e.name == "Base URL")
        .unwrap()
        .uri
        .clone();
    (manager, instance, base)
}

async fn stop(manager: &SimulatorManager, instance: SimulatorInstance) {
    let address = instance.bound_address;
    tokio::time::timeout(
        Duration::from_secs(3),
        manager.execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn oauth_service_protects_resources_graphql_sse_resets_and_redacts_traffic() {
    let (manager, instance, base) = start(OAuthServerConfig {
        client_id: "test-client".into(),
        client_secret: "test-secret".into(),
        api_key: "private-test-key".into(),
        ..Default::default()
    })
    .await;
    let mut events = manager.subscribe();
    let token = form(
        &base,
        &[
            ("grant_type", "client_credentials"),
            ("client_id", "test-client"),
            ("client_secret", "test-secret"),
        ],
    )
    .await;
    let token = token["access_token"].as_str().unwrap().to_string();
    for path in [
        "/resource",
        "/graphql",
        "/sse/events?count=1&interval_ms=10",
    ] {
        let method = if path == "/graphql" {
            HttpMethod::Post
        } else {
            HttpMethod::Get
        };
        let body = br#"{"query":"query { hello __schema { queryType { name } } }"}"#.to_vec();
        assert_eq!(
            request(method, format!("{base}{path}"), vec![], body.clone())
                .await
                .0,
            401
        );
        let headers = vec![
            ("Authorization".into(), format!("Bearer {token}")),
            ("Content-Type".into(), "application/json".into()),
        ];
        let result = request(method, format!("{base}{path}"), headers, body).await;
        assert_eq!(result.0, 200);
        if path == "/graphql" {
            assert!(String::from_utf8(result.2).unwrap().contains("__schema"));
        }
    }
    assert_eq!(
        request(
            HttpMethod::Get,
            format!("{base}/api-key?api_key=private-test-key"),
            vec![],
            vec![]
        )
        .await
        .0,
        200
    );
    let mutation = request(
        HttpMethod::Post,
        format!("{base}/graphql"),
        vec![
            ("X-API-Key".into(), "private-test-key".into()),
            ("Content-Type".into(), "application/json".into()),
        ],
        br#"{"query":"mutation { setCounter(value: 42) }"}"#.to_vec(),
    )
    .await;
    assert!(String::from_utf8(mutation.2).unwrap().contains("42"));
    manager
        .execute(SimulatorCommand::Reset {
            simulator_id: instance.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        request(
            HttpMethod::Get,
            format!("{base}/resource"),
            vec![("Authorization".into(), format!("Bearer {token}"))],
            vec![]
        )
        .await
        .0,
        401
    );
    let mut traffic = 0;
    while let Ok(Some(event)) = tokio::time::timeout(Duration::from_millis(20), events.recv()).await
    {
        if let SimulatorEvent::Traffic { summary, .. } = event {
            traffic += 1;
            for secret in [&token, "test-secret", "private-test-key"] {
                assert!(!summary.contains(secret));
            }
        }
    }
    assert!(traffic > 8);
    stop(&manager, instance).await;
}

async fn authorization(base: &str) -> (String, String) {
    let (challenge, verifier) = oauth2::PkceCodeChallenge::new_random_sha256();
    let mut url = url::Url::parse(&format!("{base}/authorize")).unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", "rustman-desktop"),
        ("redirect_uri", "http://127.0.0.1:12345/oauth/callback"),
        ("response_type", "code"),
        ("state", "test-state"),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ]);
    let response = request(HttpMethod::Get, url.into(), vec![], vec![]).await;
    assert_eq!(response.0, 303);
    let location = response
        .1
        .iter()
        .find(|(k, _)| k == "location")
        .unwrap()
        .1
        .clone();
    (location, verifier.secret().clone())
}

#[tokio::test]
async fn oauth_service_pkce_refresh_rotation_expiry_and_denial() {
    let (manager, instance, base) = start(OAuthServerConfig {
        consent: OAuthConsent::Allow,
        access_ttl_seconds: 1,
        ..Default::default()
    })
    .await;
    let (location, verifier) = authorization(&base).await;
    let pairs: std::collections::HashMap<_, _> = url::Url::parse(&location)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    assert_eq!(pairs["state"], "test-state");
    let code = &pairs["code"];
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", "rustman-desktop"),
        ("code", code),
        ("redirect_uri", "http://127.0.0.1:12345/oauth/callback"),
        ("code_verifier", &verifier),
    ];
    let tokens = form(&base, &fields).await;
    assert!(tokens.get("access_token").is_some());
    assert!(form(&base, &fields).await.get("error").is_some());
    let refresh = tokens["refresh_token"].as_str().unwrap();
    let fields = [
        ("grant_type", "refresh_token"),
        ("client_id", "rustman-desktop"),
        ("refresh_token", refresh),
    ];
    let refreshed = form(&base, &fields).await;
    assert_ne!(refreshed["refresh_token"], tokens["refresh_token"]);
    assert!(form(&base, &fields).await.get("error").is_some());
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(
        request(
            HttpMethod::Get,
            format!("{base}/resource"),
            vec![(
                "Authorization".into(),
                format!("Bearer {}", refreshed["access_token"].as_str().unwrap())
            )],
            vec![]
        )
        .await
        .0,
        401
    );
    stop(&manager, instance).await;
    let (manager, instance, base) = start(OAuthServerConfig {
        consent: OAuthConsent::Deny,
        ..Default::default()
    })
    .await;
    let (location, _) = authorization(&base).await;
    assert!(location.contains("error=access_denied"));
    assert!(!location.contains("code="));
    stop(&manager, instance).await;
}
