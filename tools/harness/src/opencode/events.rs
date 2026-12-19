use serde_json::{Map, Value};

use super::OpenCodeError;

const MAX_EVENTS: usize = 65_536;

#[derive(Clone, Debug, PartialEq)]
pub struct OpenCodeEvent {
    pub kind: String,
    pub session_id: Option<String>,
    pub text: Option<String>,
    pub usage: Option<OpenCodeUsage>,
    pub raw: Value,
}

/// Token and cost metadata reported by OpenCode, if present in its events.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenCodeUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost: Option<f64>,
}

pub(super) fn parse_events(bytes: &[u8]) -> Result<Vec<OpenCodeEvent>, OpenCodeError> {
    let text = std::str::from_utf8(bytes).map_err(|_| OpenCodeError::InvalidJsonEvent)?;
    let mut events = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if events.len() == MAX_EVENTS {
            return Err(OpenCodeError::TooManyEvents);
        }
        let raw: Value = serde_json::from_str(line).map_err(|_| OpenCodeError::InvalidJsonEvent)?;
        let Some(object) = raw.as_object() else {
            return Err(OpenCodeError::InvalidJsonEvent);
        };
        let Some(kind) = object.get("type").and_then(Value::as_str) else {
            return Err(OpenCodeError::InvalidJsonEvent);
        };
        let session_id = object
            .get("sessionID")
            .or_else(|| object.get("sessionId"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let text = if kind == "text" {
            object
                .get("part")
                .and_then(Value::as_object)
                .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                .and_then(|part| part.get("text"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        } else {
            None
        };
        let usage = parse_usage(kind, object)?;
        events.push(OpenCodeEvent {
            kind: kind.to_owned(),
            session_id,
            text,
            usage,
            raw,
        });
    }
    if events.is_empty() {
        return Err(OpenCodeError::InvalidJsonEvent);
    }
    Ok(events)
}

fn parse_usage(
    kind: &str,
    event: &Map<String, Value>,
) -> Result<Option<OpenCodeUsage>, OpenCodeError> {
    if kind != "step_finish" {
        return Ok(None);
    }
    let Some(part) = event.get("part").and_then(Value::as_object) else {
        return Ok(None);
    };
    let Some(tokens_value) = part.get("tokens") else {
        return Ok(None);
    };
    let Some(tokens) = tokens_value.as_object() else {
        return Err(OpenCodeError::InvalidJsonEvent);
    };
    let input_tokens = tokens
        .get("input")
        .and_then(Value::as_u64)
        .ok_or(OpenCodeError::InvalidJsonEvent)?;
    let output_tokens = tokens
        .get("output")
        .and_then(Value::as_u64)
        .ok_or(OpenCodeError::InvalidJsonEvent)?;
    let cost = match part.get("cost") {
        None => None,
        Some(value) => {
            let cost = value.as_f64().ok_or(OpenCodeError::InvalidJsonEvent)?;
            if !cost.is_finite() || cost < 0.0 {
                return Err(OpenCodeError::InvalidJsonEvent);
            }
            Some(cost)
        }
    };
    Ok(Some(OpenCodeUsage {
        input_tokens,
        output_tokens,
        cost,
    }))
}
