# ${{ values.name }}

${{ values.description }}

Rust HTTP API on AWS Lambda (arm64) behind an API Gateway HTTP API, storing
items in DynamoDB. Generated from the **Rust Lambda HTTP API** golden path.

```sh
make check        # fmt, clippy, unit tests, cargo-lambda package, Terraform contract
```

Routes: `GET /health`, `GET|PUT|DELETE /items/{id}` (see `openapi.yaml`).

Deployment, previews and first-time account setup: [docs/operations.md](docs/operations.md).
