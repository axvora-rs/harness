# Deployment topology validation

`.harness/topology.toml` makes deployment boundaries explicit so the same
business logic can be validated as a modular monolith, independent services,
or a hybrid before those boundaries leak into code.

```toml
schema = 1
name = "contract-hub"
deployment = "modular_monolith"   # modular_monolith | independent_services | hybrid

[[services]]
id = "app"
deployment = "modular"            # modular | independent | hybrid

[[modules]]
id = "contract-domain"
layer = "domain"                  # domain | application | infrastructure | adapter
service = "app"
owns = ["contract", "customer"]
depends_on = []

[[modules]]
id = "contract-app"
layer = "application"
service = "app"
depends_on = ["contract-domain"]

[[modules]]
id = "contract-postgres"
layer = "adapter"
service = "app"

[[contracts]]
id = "ContractRepository"
owner = "contract-app"
consumers = ["contract-postgres"]
transport = "in_process"          # in_process | http | grpc | message

[[adapters]]
id = "postgres"
module = "contract-postgres"
provider = "postgres"
implements = ["ContractRepository"]
```

## Validated invariants

| Code | Rule |
| --- | --- |
| `layer-violation` | Dependencies point inward: domain → domain; application → domain/application; infrastructure → domain/application/infrastructure; adapters may depend on anything. |
| `ownership-conflict` | A business entity is owned by exactly one module. Shared data goes through a contract. |
| `contract-hidden-network` | An `in_process` contract may not cross services. |
| `contract-needless-network` | A remote transport inside one service is flagged as a warning. |
| `cross-service-dependency-without-contract` | Cross-service module dependencies need a declared contract. |
| `adapter-layer` | Adapters must live in adapter modules. |
| `adapter-unknown-contract` | An adapter implements only declared contracts. |
| `module-cycle` | Module dependencies are acyclic. |
| `service-cycle` | Service dependency cycles are reported (warning; distributed consistency still needs review). |
| `deployment-mismatch` | Service deployment modes agree with the root topology. |
| `service-unknown` | Every module references a declared service. |

Providers are confined to adapters, so domain and application modules stay
provider-independent. Remote transports, authentication, migrations, and
consistency semantics remain explicit rather than hidden behind an in-process
call.

## Commands

```sh
axvora-harness topology show
axvora-harness topology check
axvora-harness --json topology check path/to/topology.toml
```

`check` exits with a configuration error when any error-level finding exists.
Warnings are printed but do not block.
