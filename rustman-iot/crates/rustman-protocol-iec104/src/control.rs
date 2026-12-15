//! Typed direct commands and strict reply correlation; upstream owns wire/link state.
use iec104::{
    asdu::Asdu,
    cot::Cot,
    types::{
        commands::{CSeNc1, Dco, Sco},
        quality_descriptors::Qos,
        CScNa1, CdcNa1, GenericObject, InformationObjects,
    },
    types_id::TypeId,
};
use rustman_iot_api::iec104::{Iec104Control, Iec104OperationState, Iec104Snapshot};

pub(crate) fn request(control: &Iec104Control, ca: u16) -> Asdu {
    let ioa = control.ioa();
    let (type_id, information_objects) = match control {
        Iec104Control::Single { value, .. } => (
            TypeId::C_SC_NA_1,
            InformationObjects::CScNa1(vec![GenericObject {
                address: ioa,
                object: CScNa1 {
                    sco: Sco::from_byte(u8::from(*value)),
                },
            }]),
        ),
        Iec104Control::Double { value, .. } => (
            TypeId::C_DC_NA_1,
            InformationObjects::CdcNa1(vec![GenericObject {
                address: ioa,
                object: CdcNa1 {
                    dco: Dco::from_byte(*value),
                },
            }]),
        ),
        Iec104Control::FloatSetpoint { value, .. } => (
            TypeId::C_SE_NC_1,
            InformationObjects::CSeNc1(vec![GenericObject {
                address: ioa,
                object: CSeNc1 {
                    value: *value,
                    qos: Qos::from_byte(0),
                },
            }]),
        ),
    };
    Asdu {
        type_id,
        information_objects,
        address_field: ca,
        originator_address: 0,
        sequence: false,
        test: false,
        negative: false,
        cot: Cot::Activation,
    }
}

pub(crate) fn matches(request: &Asdu, response: &Asdu) -> bool {
    !response.test
        && !response.sequence
        && response.type_id == request.type_id
        && response.address_field == request.address_field
        && response.originator_address == request.originator_address
        && response.information_objects == request.information_objects
}

pub(crate) fn expired(state: &mut Iec104Snapshot, confirmed: bool) {
    state.operation = if confirmed {
        Iec104OperationState::ConfirmedUnverified
    } else {
        Iec104OperationState::UnknownOutcome
    };
    state.message = if confirmed {
        "Control confirmed, but termination was not received. Completion is unverified. Session closed to reject late replies; reconnect and read back before deciding what to do."
    } else {
        "Control timed out without confirmation. Outcome unknown; session closed. Never replay automatically."
    }.into();
}
