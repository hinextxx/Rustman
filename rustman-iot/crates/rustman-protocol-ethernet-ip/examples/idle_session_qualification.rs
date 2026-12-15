//! Retains the frozen service's unsupported NOP path without modifying its codec.
//! This is internal loopback qualification, not external-controller conformance.
use rust_ethernet_ip::{EipClient, PlcValue};
use rustman_protocol_ethernet_ip::{EthernetIpSimulator, EthernetIpSimulatorConfig};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_mins(1), exercise()).await??;
    Ok(())
}

async fn exercise() -> Result<(), Box<dyn std::error::Error>> {
    let service = EthernetIpSimulator::start(EthernetIpSimulatorConfig::default()).await?;
    let address = service.address();
    let outcome = async {
        let mut client = EipClient::connect(&address.to_string()).await?;
        assert!(matches!(client.read_tag("Counter").await?, PlcValue::Dint(0)));
        client.write_tag("Counter", PlcValue::Dint(17)).await?;
        assert!(matches!(client.read_tag("Counter").await?, PlcValue::Dint(17)));
        println!("PASS immediate scalar read / explicit write / independent readback");

        // The public client sends NOP on the next operation after 30 seconds idle.
        tokio::time::sleep(Duration::from_secs(31)).await;
        let error = client.read_tag("Counter").await.expect_err("frozen service must expose its unsupported NOP path");
        let events = service.events_after(0, 128);
        assert!(events.iter().any(|event| event.raw.len() >= 24 && event.raw[..24] == [0; 24]), "expected the upstream NOP on the real socket");
        println!("LIMITATION idle NOP rejected by frozen service: {error}");
        drop(client);

        let mut recovered = EipClient::connect(&address.to_string()).await?;
        assert!(matches!(recovered.read_tag("Counter").await?, PlcValue::Dint(17)));
        recovered.unregister_session().await?;
        drop(recovered);
        println!("PASS explicit reconnect reads 17 without replaying the write");
        Ok::<(), Box<dyn std::error::Error>>(())
    }.await;
    service.shutdown().await?;
    drop(service);
    let rebound = tokio::net::TcpListener::bind(address).await?;
    drop(rebound);
    println!("PASS listener released: {address}");
    outcome
}
