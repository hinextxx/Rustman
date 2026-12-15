//! Finite reviewed-authoring and unchanged Axum/matchit qualification over loopback HTTP.
#[path = "support/http_peer.rs"]
mod peer;
use peer::Peer;
use rustman_application::simulators::http_routes::{RouteAction, review_route_edit};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
fn route(name: &str, path: &str, body: &str) -> HttpRouteConfig {
    HttpRouteConfig {
        name: name.into(),
        path: path.into(),
        method: HttpRouteMethod::Get,
        enabled: true,
        response: HttpResponseConfig {
            body: body.into(),
            ..Default::default()
        },
    }
}
fn profile(routes: Vec<HttpRouteConfig>) -> SimulatorProfile {
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(HttpServerConfig { tls: None, routes });
    profile
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(40), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("http-route-authoring-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let mut first = route("Conditional", "/selected", "exact\r\nbody");
    first.response.conditions.query.push(HttpHeaderConfig {
        name: "mode".into(),
        value: "special".into(),
        enabled: true,
    });
    first.response.headers.push(HttpHeaderConfig {
        name: "X-Keep-Disabled".into(),
        value: "private".into(),
        enabled: false,
    });
    first.response.sequence.push(HttpSequenceStep {
        status: 201,
        body: "exact\r\nbody".into(),
        delay_ms: 1,
    });
    let expected = vec![
        first.clone(),
        route("Fallback", "/selected", "fallback"),
        route("Parameter", "/users/{id}", "parameter"),
        route("Literal", "/users/me", "literal"),
        route("Tail", "/assets/{*tail}", "tail"),
    ];
    let mut draft = expected.clone();
    draft.swap(0, 1);
    assert!(profile(draft.clone()).validate().is_err());
    let repair = review_route_edit(&draft, 1, RouteAction::MoveUp)?;
    let mut changed_draft = draft.clone();
    changed_draft[1].response.body = "unreviewed".into();
    assert!(repair.apply(&changed_draft).is_err());
    let (routes, selected) = repair.apply(&draft)?;
    assert_eq!(routes, expected);
    assert_eq!(selected, Some(0));
    let mut malformed = draft.clone();
    malformed[1].path = "/broken/{".into();
    assert!(review_route_edit(&malformed, 1, RouteAction::MoveUp).is_err());
    let plan = review_route_edit(&routes, 0, RouteAction::Duplicate)?;
    assert_eq!(routes.len(), 5);
    let (copied, selected) = plan.apply(&routes)?;
    assert_eq!(selected, Some(1));
    assert!(
        !copied[1].enabled && copied[1].response == first.response && copied[1].path == first.path
    );
    let mut changed = routes.clone();
    changed[0].response.body = "concurrent".into();
    assert!(plan.apply(&changed).is_err());
    let (removed, _) = review_route_edit(&copied, 1, RouteAction::Delete)?.apply(&copied)?;
    assert_eq!(removed, routes);
    assert!(
        review_route_edit(&routes, 0, RouteAction::MoveDown).is_err(),
        "fallback cannot precede conditional candidate"
    );
    assert!(review_route_edit(&routes, 0, RouteAction::MoveUp).is_err());
    let (moved, selection) =
        review_route_edit(&routes, 3, RouteAction::MoveDown)?.apply(&routes)?;
    assert_eq!(selection, Some(4));
    assert_eq!(moved[4].name, "Literal");
    for path in [
        "/broken/{",
        "/{}/empty",
        "/legacy/:id",
        "/legacy/*tail",
        "/two/{*tail}/after",
        "/white space",
        "/echo",
        "/status/{another}",
    ] {
        assert!(
            profile(vec![route("Invalid", path, "")])
                .validate()
                .is_err(),
            "unexpected accepted path: {path}"
        );
    }
    assert!(
        profile(vec![
            route("One", "/users/{id}", ""),
            route("Two", "/users/{name}", "")
        ])
        .validate()
        .is_err()
    );
    let mut bad = first.clone();
    bad.response.headers.push(HttpHeaderConfig {
        name: "X-Bad".into(),
        value: "line\r\nbreak".into(),
        enabled: true,
    });
    assert!(profile(vec![bad]).validate().is_err());
    let mut crowded = routes.clone();
    crowded.extend((0..123).map(|index| {
        let mut route = first.clone();
        route.enabled = false;
        route.name = format!("Disabled {index}");
        route
    }));
    assert!(review_route_edit(&crowded, 0, RouteAction::Duplicate).is_err());

    let stored = profile(copied);
    std::fs::write(
        root.join("profile.json"),
        serde_json::to_vec_pretty(&stored)?,
    )?;
    let restored: SimulatorProfile =
        serde_json::from_slice(&std::fs::read(root.join("profile.json"))?)?;
    restored.validate()?;
    let manager = SimulatorManager::default();
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start {
            profile: restored.clone(),
        })
        .await?
    else {
        return Err("Missing service".into());
    };
    let base = format!("http://{}", instance.bound_address);
    let mut events = manager.subscribe();
    let mut occupied = SimulatorProfile::loopback(SimulatorKind::Sse);
    occupied.bind = instance.bound_address;
    assert!(manager.execute(SimulatorCommand::Start { profile: occupied }).await.is_err());
    let Some(SimulatorEvent::StateChanged { instance: starting }) = events.recv().await else {
        return Err("Missing failed-start admission event".into());
    };
    assert_eq!(starting.state, SimulatorState::Starting);
    let Some(SimulatorEvent::StateChanged { instance: failed }) = events.recv().await else {
        return Err("Missing failed-start terminal state".into());
    };
    assert_eq!(failed.id, starting.id);
    assert_eq!(failed.state, SimulatorState::Failed);
    assert!(matches!(events.recv().await, Some(SimulatorEvent::Failed { simulator_id: Some(id), .. }) if id == failed.id));
    let SimulatorResult::Started(sse) = manager.execute(SimulatorCommand::Start {
        profile: SimulatorProfile::loopback(SimulatorKind::Sse),
    }).await? else {
        return Err("SSE retry did not start".into());
    };
    let mut client = Peer::new().await?;
    for (path, code, body) in [
        ("/selected?mode=special", 201, "exact\r\nbody"),
        ("/selected", 200, "fallback"),
        ("/users/me", 200, "literal"),
        ("/users/42", 200, "parameter"),
        ("/assets/a/b", 200, "tail"),
        ("/assets", 404, ""),
    ] {
        assert_eq!(
            client.get(format!("{base}{path}"), vec![]).await?,
            (code, body.as_bytes().to_vec())
        );
    }
    let invalid = profile(vec![route("Broken", "/broken/{", "")]);
    assert!(
        manager
            .execute(SimulatorCommand::Start { profile: invalid })
            .await
            .is_err()
    );
    assert_eq!(
        client.get(format!("{base}/users/me"), vec![]).await?.1,
        b"literal"
    );
    client.close().await?;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        })
        .await?;
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    let SimulatorResult::Instances(active) = manager.execute(SimulatorCommand::List).await? else {
        return Err("Missing independent service list".into());
    };
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, sse.id);
    manager.execute(SimulatorCommand::Stop { simulator_id: sse.id }).await?;
    drop(tokio::net::TcpListener::bind(sse.bound_address).await?);
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile: restored })
        .await?
    else {
        return Err("Missing restarted service".into());
    };
    let mut client = Peer::new().await?;
    assert_eq!(
        client
            .get(
                format!("http://{}/selected?mode=special", instance.bound_address),
                vec![]
            )
            .await?
            .1,
        b"exact\r\nbody"
    );
    client.close().await?;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        })
        .await?;
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    std::fs::write(
        root.join("result.txt"),
        "PASS: reviewed repair of conditional/fallback order, malformed repair rejection, reviewed disabled duplicate, stale edit rejection, invalid reordering, exact body/conditions/sequence preservation, Axum literal/parameter/tail precedence, malformed and conflicting path rejection without panic or listener replacement, occupied-port terminal failure event, free-port retry, independent service stop, profile JSON restore, explicit start/stop/rebind. Internal loopback only; GUI profile Save remains native acceptance.\n",
    )?;
    println!("HTTP route authoring acceptance passed: {}", root.display());
    Ok(())
}
