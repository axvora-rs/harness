use serde_json::json;

use crate::application::{AppError, DomainEvent};

pub(super) fn encode_event(event: &DomainEvent) -> (String, serde_json::Value) {
    match event {
        DomainEvent::CustomerCreated { tenant, customer } => (
            tenant.clone(),
            json!({ "tenant": tenant, "customer": customer }),
        ),
        DomainEvent::ContractCreated {
            tenant,
            contract,
            customer,
            value_cents,
        } => (
            tenant.clone(),
            json!({
                "tenant": tenant,
                "contract": contract,
                "customer": customer,
                "value_cents": value_cents,
            }),
        ),
        DomainEvent::ContractActivated { tenant, contract } => (
            tenant.clone(),
            json!({ "tenant": tenant, "contract": contract }),
        ),
    }
}

pub(super) fn decode_event(kind: &str, payload: &str) -> Result<DomainEvent, AppError> {
    let value: serde_json::Value = serde_json::from_str(payload)
        .map_err(|error| AppError::Storage(format!("invalid event payload: {error}")))?;
    let text = |name: &str| -> Result<String, AppError> {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| AppError::Storage(format!("event `{kind}` is missing `{name}`")))
    };
    match kind {
        "customer.created" => Ok(DomainEvent::CustomerCreated {
            tenant: text("tenant")?,
            customer: text("customer")?,
        }),
        "contract.created" => Ok(DomainEvent::ContractCreated {
            tenant: text("tenant")?,
            contract: text("contract")?,
            customer: text("customer")?,
            value_cents: value
                .get("value_cents")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| {
                    AppError::Storage("contract event is missing `value_cents`".into())
                })?,
        }),
        "contract.activated" => Ok(DomainEvent::ContractActivated {
            tenant: text("tenant")?,
            contract: text("contract")?,
        }),
        other => Err(AppError::Storage(format!("unknown event kind `{other}`"))),
    }
}
