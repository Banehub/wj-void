use serde::Serialize;

use crate::messages::{ClientMessage, ServerMessage};

/// Protocol version carried by every envelope as `"v"`. Mismatched versions
/// are rejected with a `PROTOCOL_VERSION` error.
pub const PROTOCOL_VERSION: u16 = 1;

/// Server-to-client ping interval. Must stay well under Cloudflare's ~100 s
/// idle timeout for WebSocket connections through the proxy.
pub const HEARTBEAT_INTERVAL_SECS: u64 = 25;

// Compile-time pin: heartbeats must stay under Cloudflare's idle timeout.
const _: () = assert!(HEARTBEAT_INTERVAL_SECS < 100);

pub fn check_version(v: u16) -> Result<(), String> {
    if v == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(format!(
            "PROTOCOL_VERSION: protocol version {v}, expected {PROTOCOL_VERSION}"
        ))
    }
}

fn inject_v(msg: &impl Serialize) -> serde_json::Result<String> {
    let mut value = serde_json::to_value(msg)?;
    if let Some(map) = value.as_object_mut() {
        map.insert("v".into(), serde_json::json!(PROTOCOL_VERSION));
    } else {
        return Err(serde::ser::Error::custom(
            "message did not serialize to an object",
        ));
    }
    serde_json::to_string(&value)
}

pub fn encode_server(msg: &ServerMessage) -> String {
    inject_v(msg).expect("ServerMessage always serializes to an object")
}

pub fn encode_client(msg: &ClientMessage) -> String {
    inject_v(msg).expect("ClientMessage always serializes to an object")
}

fn extract<T: serde::de::DeserializeOwned>(raw: &str) -> Result<(u16, T), String> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid JSON: {e}"))?;
    let v = match value.get("v").and_then(serde_json::Value::as_u64) {
        Some(v) if v <= u16::MAX as u64 => v as u16,
        _ => return Err("missing or invalid protocol version field 'v'".into()),
    };
    check_version(v)?;
    let msg: T =
        serde_json::from_value(value).map_err(|e| format!("unrecognized message: {e}"))?;
    Ok((v, msg))
}

pub fn parse_client(raw: &str) -> Result<(u16, ClientMessage), String> {
    extract(raw)
}

pub fn parse_server(raw: &str) -> Result<(u16, ServerMessage), String> {
    extract(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::ServerMessage;

    #[test]
    fn encoded_envelope_carries_version_and_type() {
        let json = encode_server(&ServerMessage::Pong);
        assert!(json.contains("\"v\":1"), "got {json}");
        assert!(json.contains("\"type\":\"pong\""), "got {json}");
    }

    #[test]
    fn parse_round_trips_through_envelope() {
        let msg = ClientMessage::SendMessage {
            channel_id: 7,
            content: "hey".into(),
            client_msg_id: "abc".into(),
        };
        let (v, back) = parse_client(&encode_client(&msg)).expect("parse");
        assert_eq!(v, PROTOCOL_VERSION);
        assert_eq!(msg, back);
    }

    #[test]
    fn version_mismatch_is_rejected_with_protocol_version_code() {
        assert!(check_version(2)
            .unwrap_err()
            .contains("PROTOCOL_VERSION"));
        assert!(check_version(PROTOCOL_VERSION).is_ok());
        let parsed = parse_client(r#"{"v":999,"type":"ping"}"#);
        assert!(
            parsed.unwrap_err().contains("PROTOCOL_VERSION"),
            "error should name the failure mode"
        );
    }

    #[test]
    fn garbage_and_unknown_types_are_errors_not_panics() {
        assert!(parse_client("not json at all").is_err());
        assert!(parse_client(r#"{"v":1,"type":"nonsense"}"#).is_err());
        assert!(parse_client(r#"{"type":"ping"}"#).is_err()); // missing v
    }

}
