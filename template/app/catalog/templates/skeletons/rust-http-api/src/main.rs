//! Lambda entry point: wires the DynamoDB store into the HTTP handler.
use http_api::{DynamoStore, handle};
use lambda_http::{Error, run, service_fn, tracing};

#[tokio::main]
async fn main() -> Result<(), Error> {
    // Honors the function's JSON log format and log level settings.
    tracing::init_default_subscriber();

    let table = std::env::var("TABLE_NAME").map_err(|_| "TABLE_NAME is not set")?;
    let config = aws_config::load_from_env().await;
    let store = DynamoStore::new(aws_sdk_dynamodb::Client::new(&config), table);

    run(service_fn(|request| handle(&store, request))).await
}
