//! Persistence behind a trait so the handler is testable without AWS.
use crate::Item;
use aws_sdk_dynamodb::{Client, types::AttributeValue};
use std::{collections::HashMap, future::Future};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("dynamodb: {0}")]
    Dynamo(String),
    #[error("stored item is malformed: missing {0}")]
    Malformed(&'static str),
}

pub trait Store: Send + Sync {
    fn get(&self, id: &str) -> impl Future<Output = Result<Option<Item>, StoreError>> + Send;
    fn put(&self, item: Item) -> impl Future<Output = Result<(), StoreError>> + Send;
    fn delete(&self, id: &str) -> impl Future<Output = Result<bool, StoreError>> + Send;
}

/// DynamoDB table keyed by `id`.
pub struct DynamoStore {
    client: Client,
    table: String,
}

impl DynamoStore {
    pub fn new(client: Client, table: String) -> Self {
        Self { client, table }
    }
}

fn dynamo<E: std::fmt::Display>(error: E) -> StoreError {
    StoreError::Dynamo(error.to_string())
}

fn text(item: &HashMap<String, AttributeValue>, key: &'static str) -> Option<String> {
    item.get(key).and_then(|v| v.as_s().ok()).cloned()
}

impl Store for DynamoStore {
    async fn get(&self, id: &str) -> Result<Option<Item>, StoreError> {
        let output = self
            .client
            .get_item()
            .table_name(&self.table)
            .key("id", AttributeValue::S(id.to_owned()))
            .consistent_read(true)
            .send()
            .await
            .map_err(dynamo)?;
        output
            .item
            .map(|item| {
                Ok(Item {
                    id: text(&item, "id").ok_or(StoreError::Malformed("id"))?,
                    name: text(&item, "name").ok_or(StoreError::Malformed("name"))?,
                    description: text(&item, "description"),
                })
            })
            .transpose()
    }

    async fn put(&self, item: Item) -> Result<(), StoreError> {
        let mut request = self
            .client
            .put_item()
            .table_name(&self.table)
            .item("id", AttributeValue::S(item.id))
            .item("name", AttributeValue::S(item.name));
        if let Some(description) = item.description {
            request = request.item("description", AttributeValue::S(description));
        }
        request.send().await.map_err(dynamo)?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<bool, StoreError> {
        let output = self
            .client
            .delete_item()
            .table_name(&self.table)
            .key("id", AttributeValue::S(id.to_owned()))
            .return_values(aws_sdk_dynamodb::types::ReturnValue::AllOld)
            .send()
            .await
            .map_err(dynamo)?;
        Ok(output.attributes.is_some())
    }
}
