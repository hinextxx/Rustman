use iec104::{asdu::Asdu, types::InformationObjects};
use rustman_iot_api::{
    iec104::{Iec104Event, Iec104Point, Iec104Snapshot, MAX_EVENTS, MAX_POINTS},
    DataValue,
};

pub(crate) fn event(state: &mut Iec104Snapshot, message: String) {
    if state.events.len() == MAX_EVENTS {
        state.events.remove(0);
        state.events_discarded = state.events_discarded.saturating_add(1);
    }
    state.event_sequence = state.event_sequence.saturating_add(1);
    state.events.push(Iec104Event {
        sequence: state.event_sequence,
        received_ms: now_ms(),
        message,
    });
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

pub(crate) fn receive(state: &mut Iec104Snapshot, asdu: &Asdu, ca: u16) -> Result<(), String> {
    state.received_asdus += 1;
    event(
        state,
        format!(
            "RX {:?} / {:?} / CA {}{}{}",
            asdu.type_id,
            asdu.cot,
            asdu.address_field,
            if asdu.test { " / TEST" } else { "" },
            if asdu.negative { " / NEGATIVE" } else { "" }
        ),
    );
    // Test, negative and unrelated-station ASDUs must not become live plant values.
    if asdu.test || asdu.negative || asdu.address_field != ca {
        return Ok(());
    }
    let received_ms = now_ms();
    let mut insert = |ioa, value, quality| -> Result<(), String> {
        let point = Iec104Point {
            common_address: ca,
            ioa,
            type_name: format!("{:?}", asdu.type_id),
            value,
            quality,
            cause: format!("{:?}", asdu.cot),
            received_ms,
        };
        if let Some(old) = state.points.iter_mut().find(|p| p.ioa == ioa) {
            *old = point;
        } else {
            if state.points.len() >= MAX_POINTS {
                return Err(
                    "Point limit reached (256); reconnect with a smaller station scope".into(),
                );
            }
            state.points.push(point);
            state.points.sort_by_key(|p| p.ioa);
        }
        Ok(())
    };
    match &asdu.information_objects {
        InformationObjects::MSpNa1(points) => {
            for p in points {
                insert(
                    p.address,
                    DataValue::Boolean(p.object.siq.to_byte() & 1 != 0),
                    format!("0x{:02X}", p.object.siq.to_byte() & 0xf0),
                )?;
            }
        }
        InformationObjects::MDpNa1(points) => {
            for p in points {
                insert(
                    p.address,
                    DataValue::Unsigned(u64::from(p.object.diq.to_byte() & 3)),
                    format!("0x{:02X}", p.object.diq.to_byte() & 0xf0),
                )?;
            }
        }
        InformationObjects::MMeNb1(points) => {
            for p in points {
                insert(
                    p.address,
                    DataValue::Signed(i64::from(p.object.sva)),
                    format!("0x{:02X}", p.object.qds.to_byte()),
                )?;
            }
        }
        InformationObjects::MMeNc1(points) => {
            for p in points {
                let value = f64::from(p.object.value);
                insert(
                    p.address,
                    if value.is_finite() {
                        DataValue::Float(value)
                    } else {
                        DataValue::Null
                    },
                    format!(
                        "0x{:02X}{}",
                        p.object.qds.to_byte(),
                        if value.is_finite() {
                            ""
                        } else {
                            " / non-finite"
                        }
                    ),
                )?;
            }
        }
        InformationObjects::CIcNa1(_)
        | InformationObjects::MEiNa1(_)
        | InformationObjects::CScNa1(_)
        | InformationObjects::CdcNa1(_)
        | InformationObjects::CSeNc1(_) => {}
        _ => state.unsupported_asdus += 1,
    }
    Ok(())
}
