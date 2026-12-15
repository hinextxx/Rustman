//! Finite response order, concurrent admission, reset and Stop over real HTTP.
#[path="support/http_peer.rs"]
mod peer;
use peer::Peer;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf,time::Duration};
type Result<T> = std::result::Result<T,Box<dyn std::error::Error + Send + Sync>>;
fn route(path:&str,exhaustion:HttpSequenceExhaustion)->HttpRouteConfig {
    HttpRouteConfig {name:path.into(),path:path.into(),method:HttpRouteMethod::Get,enabled:true,
        response:HttpResponseConfig {sequence:vec![
            HttpSequenceStep{status:503,body:"first".into(),delay_ms:120},
            HttpSequenceStep{status:503,body:"second".into(),delay_ms:20},
            HttpSequenceStep{status:200,body:"third".into(),delay_ms:0},
        ],exhaustion,..Default::default()}}
}
#[tokio::main]
async fn main()->Result<()> {tokio::time::timeout(Duration::from_secs(30),qualify()).await?}
async fn qualify()->Result<()> {
    let root=PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join(format!("http-sequences-{}",std::process::id()));std::fs::create_dir(&root)?;
    let manager=SimulatorManager::default();let mut events=manager.subscribe();
    let mut slow=route("/slow",HttpSequenceExhaustion::HoldLast);slow.response.sequence[0].delay_ms=30000;
    let mut profile=SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config=SimulatorConfig::Http(HttpServerConfig {tls:None,routes:vec![route("/hold",HttpSequenceExhaustion::HoldLast),route("/finite",HttpSequenceExhaustion::StopMatching),slow]});
    let SimulatorResult::Started(instance)=manager.execute(SimulatorCommand::Start{profile}).await? else {return Err("Missing HTTP service".into())};
    let base=format!("http://{}",instance.bound_address);let mut client=Peer::new().await?;
    for (status,body) in [(503,"first"),(503,"second"),(200,"third"),(200,"third")] {
        assert_eq!(client.get(format!("{base}/hold"),vec![]).await?,(status,body.as_bytes().to_vec()));
    }
    for status in [503,503,200,404] {assert_eq!(client.get(format!("{base}/finite"),vec![]).await?.0,status);}
    manager.execute(SimulatorCommand::Reset{simulator_id:instance.id.clone()}).await?;
    let mut tasks=vec![];
    for _ in 0..3 {let url=format!("{base}/hold");tasks.push(tokio::spawn(async move {let mut peer=Peer::new().await?;let reply=peer.get(url,vec![]).await?;peer.close().await?;Ok::<_,Box<dyn std::error::Error + Send + Sync>>(reply)}));}
    let mut replies=std::collections::BTreeSet::new();for task in tasks {replies.insert(task.await??);}
    assert_eq!(replies.len(),3);assert!(replies.contains(&(200,b"third".to_vec())));
    assert!(replies.contains(&(503,b"first".to_vec())));assert!(replies.contains(&(503,b"second".to_vec())));
    manager.execute(SimulatorCommand::Reset{simulator_id:instance.id.clone()}).await?;
    assert_eq!(client.get(format!("{base}/hold"),vec![]).await?.1,b"first");
    client.close().await?;
    let slow_url=format!("{base}/slow");
    let pending=tokio::spawn(async move {let mut peer=Peer::new().await?;let result=peer.get(slow_url,vec![]).await;peer.close().await?;result});
    tokio::time::timeout(Duration::from_secs(5),async {
        while let Some(event)=events.recv().await {if matches!(event,SimulatorEvent::Traffic{direction:TrafficDirection::ClientToServer,ref summary,..}if summary.contains("/slow")){break;}}
    }).await?;
    tokio::time::timeout(Duration::from_secs(2),manager.execute(SimulatorCommand::Stop{simulator_id:instance.id})).await??;
    assert_eq!(pending.await??.0,503);
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    std::fs::write(root.join("result.txt"),"PASS: 503/503/200, hold-last, stop-matching, three concurrent admissions without duplicate positions, reset, 30-second delayed response released by Stop within two seconds, port rebind\n")?;
    println!("PASS: finite HTTP sequence admission/reset/Stop; {}",root.display());Ok(())
}
