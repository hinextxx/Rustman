//! Explicit two-meter loopback and owned-PTY process acceptance.
use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Read, Dlt645Reading, Dlt645Transport},
    BackendCommand, BackendResult, DataValue, ProtocolId, SerialParity, SerialSettings,
    SimulatorDataPoint, SimulatorPointAccess, SimulatorProfile,
};
use rustman_iot_application::{validate_dlt645_read_list, Dlt645ReadCycle, Dlt645WorkspaceDraft};
use rustman_iot_client::ChildBackendClient;
use rustman_serial::test_support::SocatPair;
use std::time::Duration;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn definitions(targets: Vec<Dlt645Read>) -> Result<Dlt645ReadCycle> {
    let draft = Dlt645WorkspaceDraft {
        read_list: targets.clone(),
        ..Default::default()
    };
    let json = serde_json::to_string(&draft)?;
    assert_eq!(serde_json::from_str::<Dlt645WorkspaceDraft>(&json)?, draft);
    assert!(!json.contains("polling") && !json.contains("cursor"));
    assert!(validate_dlt645_read_list(&vec![targets[0].clone(); 33]).is_err());
    assert!(validate_dlt645_read_list(&[targets[0].clone(), targets[0].clone()]).is_err());
    Ok(Dlt645ReadCycle::new(targets)?)
}

async fn exercise(
    service: &mut ChildBackendClient,
    client: &mut ChildBackendClient,
    serial: bool,
) -> Result<()> {
    let pair = serial.then(SocatPair::spawn);
    let mut profile = SimulatorProfile::new(ProtocolId::Dlt645, "127.0.0.1:0");
    let settings = |second| SerialSettings {
        device: pair.as_ref().unwrap().config(second).device,
        baud_rate: 2400,
        parity: SerialParity::None,
        stop_bits: 1,
        virtual_port: true,
    };
    if serial {
        profile.options.insert(
            "serial_settings".into(),
            DataValue::Text(serde_json::to_string(&settings(false))?),
        );
    }
    let targets = vec![
        Dlt645Read {
            meter: "000000000011".into(),
            identifier: 0x0001_0000,
        },
        Dlt645Read {
            meter: "000000000012".into(),
            identifier: 0x0002_0000,
        },
    ];
    for (i, target) in targets.iter().enumerate() {
        profile.points.push(SimulatorDataPoint::new(
            format!("meter-{i}"),
            "",
            format!("Meter {i}"),
            format!("{}:{:08X}", target.meter, target.identifier),
            "float64",
            DataValue::Float(if i == 0 { 2.75 } else { 31.25 }),
            SimulatorPointAccess::ReadOnly,
        ));
    }
    let BackendResult::SimulatorStarted(info) = service
        .request(BackendCommand::StartConfiguredSimulator { profile })
        .await?
    else {
        return Err("Missing service".into());
    };
    let transport = if serial {
        Dlt645Transport::Serial {
            settings: settings(true),
        }
    } else {
        Dlt645Transport::Tcp {
            host: info.endpoint.host.clone(),
            port: info.endpoint.port,
        }
    };
    let BackendResult::Connected { session_id } = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Dlt645,
            options: Dlt645Connection {
                transport,
                timeout_ms: 1000,
            }
            .options()?,
        })
        .await?
    else {
        return Err("Missing client".into());
    };
    let mut cycle = definitions(targets)?;
    let mut count = 0;
    while let Some(target) = cycle.current().cloned() {
        let BackendResult::Operation(reply) = client
            .request(BackendCommand::Execute {
                session_id: session_id.clone(),
                request: target.request()?,
            })
            .await?
        else {
            return Err("Missing reading".into());
        };
        let reading = Dlt645Reading::from_value(&reply.value)?;
        let mut incorrect = reading.clone();
        incorrect.meter = "000000000099".into();
        assert!(cycle.accept(&incorrect).is_err());
        assert_eq!(cycle.current(), Some(&target));
        cycle.accept(&reading)?;
        assert!((reading.value.unwrap() - if count == 0 { 2.75 } else { 31.25 }).abs() < 1e-9);
        count += 1;
    }
    assert_eq!(count, 2);
    client
        .request(BackendCommand::Disconnect { session_id })
        .await?;
    service
        .request(BackendCommand::StopSimulator {
            simulator_id: info.id,
        })
        .await?;
    println!("PASS: {} two-meter sequential attribution; mismatched completion rejected; bounded inactive definitions", if serial { "socat serial" } else { "TCP gateway" });
    Ok(())
}
async fn qualify() -> Result<()> {
    let path = std::env::var("RUSTMAN_IOTD_PATH")?;
    let mut service = ChildBackendClient::spawn(&path)?;
    let mut client = ChildBackendClient::spawn(&path)?;
    let result = async {
        exercise(&mut service, &mut client, false).await?;
        exercise(&mut service, &mut client, true).await
    }
    .await;
    client.shutdown().await?;
    service.shutdown().await?;
    result
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}
