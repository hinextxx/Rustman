//! Actual client/server route-selection acceptance; no unit-test harness.
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf,time::Duration};
type Result<T> = std::result::Result<T,Box<dyn std::error::Error + Send + Sync>>;
#[path="support/http_peer.rs"]
mod peer;
use peer::Peer;
fn condition(name:&str,value:&str)->HttpHeaderConfig {HttpHeaderConfig{name:name.into(),value:value.into(),enabled:true}}
fn route(name:&str,path:&str,code:u16,conditions:HttpConditions)->HttpRouteConfig {
    HttpRouteConfig{name:name.into(),path:path.into(),method:HttpRouteMethod::Get,enabled:true,
        response:HttpResponseConfig{status:code,body:name.into(),conditions,..Default::default()}}
}
#[tokio::main]
async fn main()->Result<()> {tokio::time::timeout(Duration::from_secs(30),qualify()).await?}
async fn qualify()->Result<()> {
    let root=PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join(format!("http-conditions-{}",std::process::id()));std::fs::create_dir(&root)?;
    let conditions=HttpConditions{query:vec![condition("mode","a b")],headers:vec![condition("X-Mode","exact")]};
    let routes=vec![route("matched","/configured",201,conditions.clone()),route("fallback","/configured",202,Default::default()),route("conditional-only","/only",203,conditions.clone())];
    let mut profile=SimulatorProfile::loopback(SimulatorKind::Http);profile.config=SimulatorConfig::Http(HttpServerConfig{tls:None,routes});
    let manager=SimulatorManager::default();
    let SimulatorResult::Started(instance)=manager.execute(SimulatorCommand::Start{profile:profile.clone()}).await? else {return Err("Missing HTTP service".into())};
    let base=format!("http://{}",instance.bound_address);
    let mut client=Peer::new().await?;
    for(path,headers,expected)in [
        ("/configured?mode=a+b",vec![condition("x-mode","exact")],201),
        ("/configured?mode=a%20b",vec![condition("X-MODE","exact")],201),
        ("/configured?mode=a+b",vec![],202),
        ("/configured?mode=a+b&mode=a+b",vec![condition("x-mode","exact")],202),
        ("/configured?mode=a+b",vec![condition("x-mode","exact"),condition("X-Mode","exact")],202),
        ("/only?mode=wrong",vec![condition("x-mode","exact")],404),
    ] {
        assert_eq!(client.get(format!("{base}{path}"),headers.into_iter().map(|r|(r.name,r.value)).collect()).await?.0,expected);
    }
    let SimulatorConfig::Http(config)=&mut profile.config else {unreachable!()};
    config.routes.push(config.routes[0].clone());
    assert!(manager.execute(SimulatorCommand::Start{profile:profile.clone()}).await.is_err());
    assert_eq!(client.get(format!("{base}/configured"),vec![]).await?.0,202);
    let SimulatorConfig::Http(config)=&mut profile.config else {unreachable!()};config.routes.pop();config.routes.swap(0,1);
    assert!(profile.validate().is_err());
    client.close().await?;
    manager.execute(SimulatorCommand::Stop{simulator_id:instance.id}).await?;
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    std::fs::write(root.join("result.txt"),"PASS: ordered exact query/header match, decoded query, repeated value rejection, fallback/404, invalid replacement leaves running routes intact, cleanup\n")?;
    println!("PASS: HTTP conditional responses; {}",root.display()); Ok(())
}
