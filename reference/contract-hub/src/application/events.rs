//! Domain events emitted by use cases.

/// A business fact another component may react to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DomainEvent {
    CustomerCreated {
        tenant: String,
        customer: String,
    },
    ContractCreated {
        tenant: String,
        contract: String,
        customer: String,
        value_cents: u64,
    },
    ContractActivated {
        tenant: String,
        contract: String,
    },
}

impl DomainEvent {
    /// Stable event name for transports and logs.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::CustomerCreated { .. } => "customer.created",
            Self::ContractCreated { .. } => "contract.created",
            Self::ContractActivated { .. } => "contract.activated",
        }
    }
}
