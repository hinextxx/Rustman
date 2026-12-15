use bacnet_types::enums::{ObjectType, PropertyIdentifier};
use bacnet_types::primitives::ObjectIdentifier;
use rustman_iot_runtime::RuntimeError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BacnetTarget {
    pub object_identifier: ObjectIdentifier,
    pub property_identifier: PropertyIdentifier,
    pub array_index: Option<u32>,
}

pub(crate) fn parse_target(target: &str) -> Result<BacnetTarget, RuntimeError> {
    let (object, property) = target.trim().split_once('/').ok_or_else(|| {
        operation_error("BACnet target must use object-type:instance/property format")
    })?;
    let (object_type, instance) = object
        .rsplit_once(':')
        .ok_or_else(|| operation_error("BACnet object must use object-type:instance format"))?;
    let object_type = parse_object_type(object_type)?;
    let instance = instance
        .parse::<u32>()
        .map_err(|_| operation_error("BACnet object instance must be an unsigned integer"))?;
    let object_identifier = ObjectIdentifier::new_addressable(object_type, instance)
        .map_err(|error| operation_error(error.to_string()))?;
    let (property, array_index) = parse_property_and_index(property)?;
    Ok(BacnetTarget {
        object_identifier,
        property_identifier: parse_property(property)?,
        array_index,
    })
}

fn parse_property_and_index(property: &str) -> Result<(&str, Option<u32>), RuntimeError> {
    let property = property.trim();
    let Some(property_without_end) = property.strip_suffix(']') else {
        return Ok((property, None));
    };
    let (property, index) = property_without_end
        .rsplit_once('[')
        .ok_or_else(|| operation_error("BACnet array property must use property[index] format"))?;
    let index = index
        .parse::<u32>()
        .map_err(|_| operation_error("BACnet array index must be an unsigned integer"))?;
    Ok((property, Some(index)))
}

fn parse_object_type(value: &str) -> Result<ObjectType, RuntimeError> {
    let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
    let object_type = match normalized.as_str() {
        "analog-input" => ObjectType::ANALOG_INPUT,
        "analog-output" => ObjectType::ANALOG_OUTPUT,
        "analog-value" => ObjectType::ANALOG_VALUE,
        "binary-input" => ObjectType::BINARY_INPUT,
        "binary-output" => ObjectType::BINARY_OUTPUT,
        "binary-value" => ObjectType::BINARY_VALUE,
        "device" => ObjectType::DEVICE,
        "multi-state-input" => ObjectType::MULTI_STATE_INPUT,
        "multi-state-output" => ObjectType::MULTI_STATE_OUTPUT,
        "multi-state-value" => ObjectType::MULTI_STATE_VALUE,
        "character-string-value" | "characterstring-value" => ObjectType::CHARACTERSTRING_VALUE,
        "integer-value" => ObjectType::INTEGER_VALUE,
        "large-analog-value" => ObjectType::LARGE_ANALOG_VALUE,
        "octet-string-value" | "octetstring-value" => ObjectType::OCTETSTRING_VALUE,
        "positive-integer-value" => ObjectType::POSITIVE_INTEGER_VALUE,
        raw => {
            let raw = raw.parse::<u32>().map_err(|_| {
                operation_error(format!("unsupported BACnet object type '{value}'"))
            })?;
            if raw > 0x3ff {
                return Err(operation_error("BACnet object type must fit in 10 bits"));
            }
            ObjectType::from_raw(raw)
        }
    };
    Ok(object_type)
}

fn parse_property(value: &str) -> Result<PropertyIdentifier, RuntimeError> {
    let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
    let property = match normalized.as_str() {
        "present-value" => PropertyIdentifier::PRESENT_VALUE,
        "object-identifier" => PropertyIdentifier::OBJECT_IDENTIFIER,
        "object-name" => PropertyIdentifier::OBJECT_NAME,
        "object-type" => PropertyIdentifier::OBJECT_TYPE,
        "description" => PropertyIdentifier::DESCRIPTION,
        "status-flags" => PropertyIdentifier::STATUS_FLAGS,
        "event-state" => PropertyIdentifier::EVENT_STATE,
        "out-of-service" => PropertyIdentifier::OUT_OF_SERVICE,
        "units" => PropertyIdentifier::UNITS,
        "priority-array" => PropertyIdentifier::PRIORITY_ARRAY,
        "relinquish-default" => PropertyIdentifier::RELINQUISH_DEFAULT,
        "object-list" => PropertyIdentifier::OBJECT_LIST,
        "active-text" => PropertyIdentifier::ACTIVE_TEXT,
        "inactive-text" => PropertyIdentifier::INACTIVE_TEXT,
        "vendor-name" => PropertyIdentifier::VENDOR_NAME,
        "vendor-identifier" => PropertyIdentifier::VENDOR_IDENTIFIER,
        "model-name" => PropertyIdentifier::MODEL_NAME,
        raw => {
            let raw = raw
                .parse::<u32>()
                .map_err(|_| operation_error(format!("unsupported BACnet property '{value}'")))?;
            if raw > ObjectIdentifier::MAX_INSTANCE {
                return Err(operation_error(
                    "BACnet property identifier must fit in 22 bits",
                ));
            }
            PropertyIdentifier::from_raw(raw)
        }
    };
    Ok(property)
}

fn operation_error(message: impl Into<String>) -> RuntimeError {
    RuntimeError::Operation(message.into())
}
