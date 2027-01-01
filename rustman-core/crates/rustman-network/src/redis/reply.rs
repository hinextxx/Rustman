//! Retention checks do not claim to bound upstream RESP parser allocation.
use redis::Value;
use rustman_protocol_api::redis::*;

/// A peer can put credential text in either the code or detail of an error.
pub(super) fn secure_error(code: &str) -> Result<RedisReply, RedisError> {
    let code = match code {
        "NOAUTH" | "WRONGPASS" | "NOPERM" | "WRONGTYPE" | "LOADING" | "BUSY" | "TRYAGAIN"
        | "CLUSTERDOWN" | "MOVED" | "ASK" | "READONLY" | "OOM" => code,
        _ => "ERR",
    };
    server_error(code, "")
}

pub(super) fn server_error(code: &str, detail: &str) -> Result<RedisReply, RedisError> {
    if code.len() > 64 || detail.len() > 1024 {
        return Err(RedisError::ReplyTooLarge);
    }
    if !code
        .bytes()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err(RedisError::InvalidReply);
    }
    Ok(RedisReply::ServerError {
        code: code.into(),
        detail: detail.into(),
    })
}

pub(super) fn convert(value: Value) -> Result<RedisValue, RedisError> {
    walk(value, 0, &mut 0, &mut 0)
}

fn walk(
    value: Value,
    depth: usize,
    bytes: &mut usize,
    values: &mut usize,
) -> Result<RedisValue, RedisError> {
    *values = values.saturating_add(1);
    if depth > MAX_REDIS_DEPTH || *values > MAX_REDIS_VALUES {
        return Err(RedisError::ReplyTooLarge);
    }
    let result = match value {
        Value::Nil => RedisValue::Nil,
        Value::Int(integer) => RedisValue::Integer(integer),
        Value::BulkString(data) => {
            *bytes = bytes.saturating_add(data.len());
            RedisValue::Bytes(data)
        }
        Value::SimpleString(text) => {
            *bytes = bytes.saturating_add(text.len());
            RedisValue::Simple(text)
        }
        Value::Okay => {
            *bytes = bytes.saturating_add(2);
            RedisValue::Simple("OK".into())
        }
        Value::Array(array) => {
            if array.len() > MAX_REDIS_VALUES.saturating_sub(*values) {
                return Err(RedisError::ReplyTooLarge);
            }
            RedisValue::Array(
                array
                    .into_iter()
                    .map(|value| walk(value, depth + 1, bytes, values))
                    .collect::<Result<_, _>>()?,
            )
        }
        _ => return Err(RedisError::InvalidReply),
    };
    if *bytes > MAX_REDIS_REPLY_BYTES {
        return Err(RedisError::ReplyTooLarge);
    }
    Ok(result)
}

pub(super) fn scan(value: RedisValue) -> Result<RedisReply, RedisError> {
    let RedisValue::Array(mut parts) = value else {
        return Err(RedisError::InvalidReply);
    };
    if parts.len() != 2 {
        return Err(RedisError::InvalidReply);
    }
    let Some(RedisValue::Array(keys)) = parts.pop() else {
        return Err(RedisError::InvalidReply);
    };
    let Some(RedisValue::Bytes(cursor)) = parts.pop() else {
        return Err(RedisError::InvalidReply);
    };
    if cursor.is_empty() || cursor.len() > 20 || !cursor.iter().all(u8::is_ascii_digit) {
        return Err(RedisError::InvalidReply);
    }
    let cursor = std::str::from_utf8(&cursor)
        .ok()
        .and_then(|text| text.parse().ok())
        .ok_or(RedisError::InvalidReply)?;
    let keys = keys
        .into_iter()
        .map(|value| match value {
            RedisValue::Bytes(key) => Ok(key),
            _ => Err(RedisError::InvalidReply),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RedisReply::ScanPage { cursor, keys })
}
