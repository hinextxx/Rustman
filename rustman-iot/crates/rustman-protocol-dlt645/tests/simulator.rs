use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Read, Dlt645Reading},
    ConnectionOptions, DataValue, ProtocolId, SerialParity, SerialSettings, SimulatorDataPoint,
    SimulatorPointAccess, SimulatorProfile,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_protocol_dlt645::{Dlt645Connector, Dlt645Simulator};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use rustman_iot_api::simulation::{SimulationAction, SimulationControl, SimulationPhase, SimulationRule};
use rustman_iot_simulator::simulation::SimulationRuntime;

fn profile() -> SimulatorProfile {
    let mut profile = SimulatorProfile::new(ProtocolId::Dlt645, "127.0.0.1:0");
    for (index, value) in [(11, 2.75), (12, 42.5)] {
        profile.points.push(SimulatorDataPoint::new(
            format!("meter-{index}"),
            "",
            "Energy",
            format!("{index:012}:00010000"),
            "float64",
            DataValue::Float(value),
            SimulatorPointAccess::ReadOnly,
        ));
    }
    profile
}

fn dynamic_profile() -> SimulatorProfile {
    let mut p = profile();
    p.points[0].simulation = SimulationRule::Ramp { interval_ms: 500, decreasing: false,
        step: "0.01".into(), minimum: "0".into(), maximum: "2.77".into(), wrap: false };
    p
}

async fn control(runtime: &SimulationRuntime, action: SimulationAction) {
    let snapshot = runtime.snapshot();
    let result = runtime.control(SimulationControl { instance_id: snapshot.instance_id,
        revision: snapshot.revision, point_ids: vec!["meter-11".into()], action }).await.unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
}

async fn exercise_generation(sim: &Dlt645Simulator, p: SimulatorProfile, mut client: Box<dyn ProtocolSession>) {
    let DataValue::Float(seed) = p.points[0].value else { panic!("energy seed") };
    let SimulationRule::Ramp { maximum, .. } = &p.points[0].simulation else { panic!("energy ramp") };
    let maximum = maximum.parse::<f64>().unwrap();
    let runtime = SimulationRuntime::spawn(p.points.clone(), sim.simulation_target()).unwrap();
    tokio::time::sleep(Duration::from_millis(550)).await;
    assert!((read(client.as_mut(), 11).await - seed).abs() < 1e-9);
    control(&runtime, SimulationAction::Start).await;
    control(&runtime, SimulationAction::Pause).await;
    let paused = read(client.as_mut(), 11).await;
    tokio::time::sleep(Duration::from_millis(550)).await;
    assert!((read(client.as_mut(), 11).await - paused).abs() < 1e-9);
    control(&runtime, SimulationAction::Resume).await;
    tokio::time::timeout(Duration::from_secs(4), async {
        while runtime.snapshot().points[0].phase != SimulationPhase::Completed {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.unwrap();
    assert!((read(client.as_mut(), 11).await - maximum).abs() < 1e-9);
    assert!((read(client.as_mut(), 12).await - 42.5).abs() < 1e-9);
    tokio::time::sleep(Duration::from_millis(550)).await;
    assert!((read(client.as_mut(), 11).await - maximum).abs() < 1e-9);
    control(&runtime, SimulationAction::Reset).await;
    assert!((read(client.as_mut(), 11).await - seed).abs() < 1e-9);
    assert_eq!(p.points[0].value, DataValue::Float(seed));
    let bad = sim.simulation_target().apply(&p.points[0], DataValue::Float(2.751)).await;
    assert!(bad.is_err());
    assert!((read(client.as_mut(), 11).await - seed).abs() < 1e-9);
    runtime.shutdown().await.unwrap();
    client.disconnect().await.unwrap();
    sim.shutdown().await.unwrap();
}

#[tokio::test]
async fn tcp_energy_simulation_is_explicit_precise_bounded_and_meter_isolated() {
    let p = dynamic_profile();
    let sim = Dlt645Simulator::start(p.clone()).await.unwrap();
    let client = connect(&sim, 1000).await;
    exercise_generation(&sim, p, client).await;
    let mut p = dynamic_profile();
    p.points[0].value = DataValue::Float(999_999.98);
    if let SimulationRule::Ramp { maximum, .. } = &mut p.points[0].simulation { *maximum = "999999.99".into(); }
    let sim = Dlt645Simulator::start(p.clone()).await.unwrap();
    let client = connect(&sim, 1000).await;
    exercise_generation(&sim, p, client).await;
}

#[tokio::test]
#[ignore = "Requires the configured external socat fixture"]
async fn socat_energy_simulation_controls_readback_and_release() {
    let pair = rustman_serial::test_support::SocatPair::spawn();
    let settings = |device: &std::path::Path| SerialSettings { device: device.to_string_lossy().into_owned(),
        baud_rate: 2400, parity: SerialParity::None, stop_bits: 1, virtual_port: true };
    let mut p = dynamic_profile();
    p.options.insert("serial_settings".into(), DataValue::Text(serde_json::to_string(&settings(&pair.b)).unwrap()));
    let sim = Dlt645Simulator::start(p.clone()).await.unwrap();
    let config = Dlt645Connection { transport: rustman_iot_api::dlt645::Dlt645Transport::Serial { settings: settings(&pair.a) }, timeout_ms: 1000 };
    let client = Dlt645Connector.connect(config.options().unwrap()).await.unwrap();
    exercise_generation(&sim, p, client).await;
    let _a = rustman_serial::open(&pair.config(false)).unwrap();
    let _b = rustman_serial::open(&pair.config(true)).unwrap();
}
async fn connect(simulator: &Dlt645Simulator, timeout_ms: u64) -> Box<dyn ProtocolSession> {
    let mut config = Dlt645Connection::from_options(&ConnectionOptions::new(
        simulator.endpoint(),
        Duration::from_secs(2),
    ))
    .unwrap();
    config.timeout_ms = timeout_ms;
    Dlt645Connector
        .connect(config.options().unwrap())
        .await
        .unwrap()
}
async fn read(client: &mut dyn ProtocolSession, meter: u32) -> f64 {
    let response = client
        .execute(
            Dlt645Read {
                meter: format!("{meter:012}"),
                identifier: 0x0001_0000,
            }
            .request()
            .unwrap(),
        )
        .await
        .unwrap();
    Dlt645Reading::from_value(&response.value)
        .unwrap()
        .value
        .unwrap()
}

#[tokio::test]
async fn multi_meter_reads_unknown_identifiers_and_restart_initial_values() {
    let simulator = Dlt645Simulator::start(profile()).await.unwrap();
    let endpoint = simulator.endpoint();
    let mut client = connect(&simulator, 1000).await;
    assert!((read(client.as_mut(), 11).await - 2.75).abs() < 1e-9);
    assert!((read(client.as_mut(), 12).await - 42.5).abs() < 1e-9);
    let result = client
        .execute(
            Dlt645Read {
                meter: "000000000011".into(),
                identifier: 0x1234_5678,
            }
            .request()
            .unwrap(),
        )
        .await;
    assert!(result.unwrap_err().to_string().contains("Meter error"));
    simulator.shutdown().await.unwrap();
    simulator.shutdown().await.unwrap();
    let _listener = tokio::net::TcpListener::bind(endpoint.authority())
        .await
        .unwrap();
    let restarted = Dlt645Simulator::start(profile()).await.unwrap();
    let mut client = connect(&restarted, 1000).await;
    assert!((read(client.as_mut(), 11).await - 2.75).abs() < 1e-9);
    restarted.shutdown().await.unwrap();
}

#[tokio::test]
async fn simulator_matches_independent_manufacturer_response() {
    let simulator = Dlt645Simulator::start(profile()).await.unwrap();
    let mut peer = tokio::net::TcpStream::connect(simulator.endpoint().authority())
        .await
        .unwrap();
    peer.write_all(&[
        0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x11, 4, 0x33, 0x33, 0x34, 0x33, 0xc3, 0x16,
    ])
    .await
    .unwrap();
    let mut response = [0; 24];
    peer.read_exact(&mut response).await.unwrap();
    assert_eq!(
        response,
        [
            0xfe, 0xfe, 0xfe, 0xfe, 0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x91, 8, 0x33, 0x33, 0x34,
            0x33, 0xa8, 0x35, 0x33, 0x33, 0x8a, 0x16
        ]
    );
    simulator.shutdown().await.unwrap();
    assert_eq!(peer.read(&mut [0; 1]).await.unwrap(), 0);
}

#[tokio::test]
async fn simulator_rejects_legacy_cycling_preserves_static_values_delay_and_bounded_log() {
    let mut p = profile();
    p.options
        .insert("update_interval_ms".into(), DataValue::Unsigned(500));
    assert!(Dlt645Simulator::start(p.clone()).await.is_err());
    p.options.clear();
    let simulator = Dlt645Simulator::start(p).await.unwrap();
    let mut client = connect(&simulator, 1000).await;
    let first = read(client.as_mut(), 11).await;
    tokio::time::sleep(Duration::from_millis(550)).await;
    assert!((read(client.as_mut(), 11).await - first).abs() < 1e-9);
    for _ in 0..70 {
        read(client.as_mut(), 11).await;
    }
    let log = simulator.events_after(0, 1000);
    assert_eq!(log.len(), 128);
    assert!(log[0].sequence > 1);
    simulator.shutdown().await.unwrap();
    let mut p = profile();
    p.options
        .insert("response_delay_ms".into(), DataValue::Unsigned(500));
    let simulator = Dlt645Simulator::start(p).await.unwrap();
    let mut client = connect(&simulator, 100).await;
    assert!(client
        .execute(
            Dlt645Read {
                meter: "000000000011".into(),
                identifier: 0x0001_0000
            }
            .request()
            .unwrap()
        )
        .await
        .is_err());
    tokio::time::timeout(Duration::from_millis(300), simulator.shutdown())
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn simulator_rejects_ambiguous_models_and_non_loopback_binds() {
    for case in 0..5 {
        let mut p = profile();
        match case {
            0 => p.bind = "0.0.0.0:0".into(),
            1 => p.points[0].access = SimulatorPointAccess::ReadWrite,
            2 => p.points[0].value = DataValue::Float(2.751),
            3 => p.points[0].target = "999999999999:00010000".into(),
            _ => p.points[1].target = p.points[0].target.clone(),
        }
        assert!(Dlt645Simulator::start(p).await.is_err());
    }
}

#[tokio::test]
#[ignore = "Requires the configured external socat fixture"]
async fn socat_multi_meter_service_reads_and_releases_serial_port() {
    let pair = rustman_serial::test_support::SocatPair::spawn();
    let settings = |device: &std::path::Path| SerialSettings {
        device: device.to_string_lossy().into_owned(),
        baud_rate: 2400,
        parity: SerialParity::None,
        stop_bits: 1,
        virtual_port: true,
    };
    let mut p = profile();
    p.options.insert(
        "serial_settings".into(),
        DataValue::Text(serde_json::to_string(&settings(&pair.b)).unwrap()),
    );
    let simulator = Dlt645Simulator::start(p).await.unwrap();
    let config = Dlt645Connection {
        transport: rustman_iot_api::dlt645::Dlt645Transport::Serial {
            settings: settings(&pair.a),
        },
        timeout_ms: 1000,
    };
    let mut client = Dlt645Connector
        .connect(config.options().unwrap())
        .await
        .unwrap();
    assert!((read(client.as_mut(), 11).await - 2.75).abs() < 1e-9);
    assert!((read(client.as_mut(), 12).await - 42.5).abs() < 1e-9);
    client.disconnect().await.unwrap();
    simulator.shutdown().await.unwrap();
    let _a = rustman_serial::open(&pair.config(false)).unwrap();
    let _b = rustman_serial::open(&pair.config(true)).unwrap();
}
