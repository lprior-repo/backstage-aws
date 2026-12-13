# ${{ values.name }}

${{ values.description }}

Created from the **${{ values.templateTitle }}** golden path. Owner: `${{ values.owner }}`.

## Layout

| Path | Purpose |
|---|---|
| `src/` and build files | Function code and unit tests |
| `infra/app/` | Service stack built on [serverless.tf](https://serverless.tf) modules |
| `infra/modules/function/` | Platform Lambda wrapper: Graviton, X-Ray, JSON logs, boundary, `live` alias, alarms |
| `infra/bootstrap/` | Once-per-account OIDC deploy role, permissions boundary and state bucket |
| `deploy/*.env` | Non-secret per-environment settings and `TF_VAR_*` Terraform inputs |
| `.github/workflows/` | CI, PR previews, and main -> preview -> production |

## Everyday commands

```sh
make check                     # lint, unit tests, package, Terraform contract (offline)
make deploy STAGE=preview APPROVE=yes  # with short-lived preview credentials
make smoke STAGE=preview       # call the deployed service
```

See [Operations](operations.md) for first-time setup and day-2 tasks.
