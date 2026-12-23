//! Reference journey: customer and contract management through real AXVORA
//! contracts, with tenant isolation, authorization, events, notifications,
//! health, and metrics.

use axvora_authz::Subject;
use axvora_tenancy::{TenantContext, TenantId};
use contract_hub::application::AppError;
use contract_hub::domain::{ContractId, ContractStatus, CustomerId};
use contract_hub::infrastructure::build_hub;

fn context(name: &str) -> TenantContext {
    TenantContext::new(TenantId::new(name).expect("valid tenant"))
}

fn member(tenant: &str) -> Subject {
    Subject::new("alice")
        .with_tenant(tenant)
        .with_role("member")
}

#[test]
fn customer_contract_journey_is_tenant_scoped_and_observable() {
    let (mut hub, health) = build_hub().expect("hub composes");
    health.mark_ready().expect("healthy");
    assert!(health.readiness().expect("readiness").is_ready());
    assert!(
        health
            .metrics()
            .expect("metrics")
            .contains("contract_hub_ready_total")
    );

    let acme = context("acme");
    let alice = member("acme");
    let customer = hub
        .create_customer(
            &acme,
            &alice,
            CustomerId::new("cust-1").expect("id"),
            "Acme Corp",
        )
        .expect("customer created");
    assert_eq!(customer.name(), "Acme Corp");

    let contract = hub
        .create_contract(
            &acme,
            &alice,
            ContractId::new("contract-1").expect("id"),
            customer.id(),
            50_000,
        )
        .expect("contract created");
    assert_eq!(contract.value_cents(), 50_000);
    assert_eq!(hub.list_contracts(&acme, &alice).expect("list").len(), 1);

    let events = hub.events().recorded();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind(), "customer.created");
    assert_eq!(events[1].kind(), "contract.created");
    assert_eq!(hub.notifier().recorded().len(), 1);
}

#[test]
fn tenant_isolation_and_authorization_fail_closed() {
    let (mut hub, _health) = build_hub().expect("hub composes");
    let acme = context("acme");
    let alice = member("acme");
    let customer = hub
        .create_customer(
            &acme,
            &alice,
            CustomerId::new("cust-1").expect("id"),
            "Acme Corp",
        )
        .expect("customer created");

    let globex = context("globex");
    let bob = member("globex");
    let cross_tenant = hub.create_contract(
        &globex,
        &bob,
        ContractId::new("contract-x").expect("id"),
        customer.id(),
        100,
    );
    assert!(matches!(cross_tenant, Err(AppError::NotFound(_))));

    let anonymous = Subject::anonymous();
    assert!(matches!(
        hub.list_contracts(&acme, &anonymous),
        Err(AppError::Unauthorized(_))
    ));
}

#[test]
fn contract_activation_is_published_and_tenant_scoped() {
    let (mut hub, _health) = build_hub().expect("hub composes");
    let acme = context("acme");
    let alice = member("acme");
    let customer = hub
        .create_customer(
            &acme,
            &alice,
            CustomerId::new("cust-1").expect("id"),
            "Acme Corp",
        )
        .expect("customer created");
    let contract = hub
        .create_contract(
            &acme,
            &alice,
            ContractId::new("contract-1").expect("id"),
            customer.id(),
            500,
        )
        .expect("contract created");
    assert_eq!(contract.status(), ContractStatus::Draft);

    let activated = hub
        .activate_contract(&acme, &alice, contract.id())
        .expect("contract activated");
    assert_eq!(activated.status(), ContractStatus::Active);

    // Another tenant cannot activate it and learns only that it is absent.
    let globex = context("globex");
    let bob = member("globex");
    assert!(matches!(
        hub.activate_contract(&globex, &bob, contract.id()),
        Err(AppError::NotFound(_))
    ));

    let events = hub.events().recorded();
    assert_eq!(
        events.last().map(|event| event.kind()),
        Some("contract.activated")
    );

    // Activation is authorized: anonymous callers are refused.
    let anonymous = Subject::anonymous();
    assert!(matches!(
        hub.activate_contract(&acme, &anonymous, contract.id()),
        Err(AppError::Unauthorized(_))
    ));
}
