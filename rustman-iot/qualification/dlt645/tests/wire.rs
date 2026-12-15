use dlt645_2007::{
    decode_message, encode_message, Address, ApplicationBody, ApplicationLayer, ControlCode,
    DataIdentifier, Direction, Frame, FunctionCode,
};

// Tecom PM Series manual V4.3, section 6.6, printed page 22 (PDF page 25).
// These literals are independent of the candidate's encoder and tests.
const READ: [u8; 16] = [
    0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x11, 4, 0x33, 0x33, 0x34, 0x33, 0xc3, 0x16,
];
const RESPONSE: [u8; 20] = [
    0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x91, 8, 0x33, 0x33, 0x34, 0x33, 0xa8, 0x35, 0x33, 0x33, 0x8a,
    0x16,
];

#[test]
fn read_request_matches_manufacturer_frame() {
    let frame = Frame {
        address: Address::from_decimal_str("000000000011").unwrap(),
        control: ControlCode::master_request(FunctionCode::ReadData),
        payload: Vec::new(),
    };
    let app = ApplicationLayer {
        function: FunctionCode::ReadData,
        body: ApplicationBody::ReadRequest {
            identifiers: vec![DataIdentifier::from_u32(0x0001_0000)],
        },
    };
    assert_eq!(encode_message(&frame, &app, false), READ);
}

#[test]
fn response_matches_manufacturer_address_identifier_and_raw_value() {
    let (message, consumed) = decode_message(&RESPONSE, "dlt645-2007", "").unwrap();
    assert_eq!(consumed, RESPONSE.len());
    assert_eq!(message.frame.address.to_decimal_string(), "000000000011");
    assert_eq!(message.frame.control.direction, Direction::SlaveToMaster);
    let ApplicationBody::ReadResponse { items } = message.application.body else {
        panic!("Expected a read response");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].identifier.to_u32(), 0x0001_0000);
    assert_eq!(items[0].raw_data, [0x75, 0x02, 0, 0]);
}

#[test]
fn nonuniform_address_and_identifier_order_match_independent_reference() {
    let address = Address::from_decimal_str("123456789012").unwrap();
    assert_eq!(address.as_bytes(), &[0x12, 0x90, 0x78, 0x56, 0x34, 0x12]);
    // WKJay/DLT645 README: A-phase voltage request using a wildcard address.
    let frame = Frame {
        address: Address::from_bytes([0xaa; 6]).unwrap(),
        control: ControlCode::master_request(FunctionCode::ReadData),
        payload: DataIdentifier::from_u32(0x0201_0100).encode().to_vec(),
    };
    assert_eq!(
        frame.encode(false),
        [
            0x68, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0x68, 0x11, 4, 0x33, 0x34, 0x34, 0x35, 0xb1,
            0x16,
        ]
    );
}

#[test]
fn incomplete_prefixes_do_not_decode_or_panic() {
    for end in 0..RESPONSE.len() {
        assert!(Frame::decode(&RESPONSE[..end]).is_err(), "prefix {end}");
    }
    assert!(Frame::decode(&RESPONSE).is_ok());
}

#[test]
fn preambles_and_concatenated_frames_report_exact_consumption() {
    let bytes = [[0xfe; 4].as_slice(), &RESPONSE, &READ].concat();
    let (_, consumed) = Frame::decode(&bytes).unwrap();
    assert_eq!(consumed, 4 + RESPONSE.len());
    assert_eq!(Frame::decode(&bytes[consumed..]).unwrap().1, READ.len());
}

#[test]
fn bad_checksum_length_bcd_and_end_are_rejected() {
    for (index, value) in [(1, 0xfa), (7, 0x69), (9, 201), (18, 0), (19, 0)] {
        let mut bytes = RESPONSE;
        bytes[index] = value;
        assert!(Frame::decode(&bytes).is_err(), "field {index}");
    }
}

#[test]
fn simulator_response_encoding_matches_manufacturer_frame() {
    let frame = Frame {
        address: Address::from_decimal_str("000000000011").unwrap(),
        control: ControlCode::slave_response(FunctionCode::ReadData, false),
        payload: vec![0, 0, 1, 0, 0x75, 2, 0, 0],
    };
    assert_eq!(frame.encode(false), RESPONSE);
}

#[test]
fn energy_numeric_decoding_is_not_silently_raw_or_invalid() {
    let (message, _) = decode_message(&RESPONSE, "dlt645-2007", "").unwrap();
    let ApplicationBody::ReadResponse { items } = message.application.body else {
        panic!("Expected energy response");
    };
    let parsed = items[0].parsed_value.as_ref().unwrap();
    assert_eq!(parsed.as_float(), Some(2.75), "{parsed:?}");
}
