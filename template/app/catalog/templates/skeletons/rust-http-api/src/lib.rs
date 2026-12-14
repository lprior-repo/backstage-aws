//! HTTP API handler. Routing and validation are plain functions over a
//! [`Store`], so unit tests run without AWS.
mod store;

pub use store::{DynamoStore, Store, StoreError};

use lambda_http::{
    Body, Error, Request, Response,
    http::{Method, StatusCode, header::CONTENT_TYPE},
    tracing,
};
use serde::{Deserialize, Serialize};

/// A stored item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Body of `PUT /items/{id}`.
#[derive(Debug, Deserialize)]
struct ItemInput {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Serialize)]
struct Problem<'a> {
    error: &'a str,
}

/// Unwraps a store result, answering 500 (and logging the cause) on failure.
macro_rules! stored {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(%error, "store operation failed");
                return problem(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
            }
        }
    };
}

const MAX_NAME: usize = 200;
const MAX_DESCRIPTION: usize = 2_000;

/// Routes one API Gateway HTTP API request.
pub async fn handle<S: Store>(store: &S, request: Request) -> Result<Response<Body>, Error> {
    let path = request.uri().path().trim_end_matches('/').to_owned();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let method = request.method().clone();

    match (method, segments.as_slice()) {
        (Method::GET, ["health"]) => json(StatusCode::OK, &serde_json::json!({ "status": "ok" })),
        (Method::GET, ["items", id]) => {
            let Some(id) = valid_id(id) else {
                return problem(StatusCode::BAD_REQUEST, "invalid item id");
            };
            match stored!(store.get(id).await) {
                Some(item) => json(StatusCode::OK, &item),
                None => problem(StatusCode::NOT_FOUND, "item not found"),
            }
        }
        (Method::PUT, ["items", id]) => {
            let Some(id) = valid_id(id) else {
                return problem(StatusCode::BAD_REQUEST, "invalid item id");
            };
            let input: ItemInput = match serde_json::from_slice(request.body().as_ref()) {
                Ok(input) => input,
                Err(_) => return problem(StatusCode::BAD_REQUEST, "body must be JSON with a name"),
            };
            if let Some(reason) = invalid_input(&input) {
                return problem(StatusCode::UNPROCESSABLE_ENTITY, reason);
            }
            let item = Item {
                id: id.to_owned(),
                name: input.name.trim().to_owned(),
                description: input.description,
            };
            stored!(store.put(item.clone()).await);
            json(StatusCode::OK, &item)
        }
        (Method::DELETE, ["items", id]) => {
            let Some(id) = valid_id(id) else {
                return problem(StatusCode::BAD_REQUEST, "invalid item id");
            };
            if stored!(store.delete(id).await) {
                Ok(Response::builder()
                    .status(StatusCode::NO_CONTENT)
                    .body(Body::Empty)?)
            } else {
                problem(StatusCode::NOT_FOUND, "item not found")
            }
        }
        (_, ["health"] | ["items", _]) => {
            problem(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
        }
        _ => problem(StatusCode::NOT_FOUND, "route not found"),
    }
}

fn valid_id(id: &str) -> Option<&str> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then_some(id)
}

fn invalid_input(input: &ItemInput) -> Option<&'static str> {
    let name = input.name.trim();
    if name.is_empty() {
        return Some("name must not be empty");
    }
    if name.chars().count() > MAX_NAME {
        return Some("name is too long");
    }
    if input
        .description
        .as_ref()
        .is_some_and(|d| d.chars().count() > MAX_DESCRIPTION)
    {
        return Some("description is too long");
    }
    None
}

fn json<T: Serialize>(status: StatusCode, value: &T) -> Result<Response<Body>, Error> {
    Ok(Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::Text(serde_json::to_string(value)?))?)
}

fn problem(status: StatusCode, error: &str) -> Result<Response<Body>, Error> {
    json(status, &Problem { error })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tokio::sync::Mutex;

    #[derive(Default)]
    struct MemoryStore(Mutex<HashMap<String, Item>>);

    impl Store for MemoryStore {
        async fn get(&self, id: &str) -> Result<Option<Item>, StoreError> {
            Ok(self.0.lock().await.get(id).cloned())
        }
        async fn put(&self, item: Item) -> Result<(), StoreError> {
            self.0.lock().await.insert(item.id.clone(), item);
            Ok(())
        }
        async fn delete(&self, id: &str) -> Result<bool, StoreError> {
            Ok(self.0.lock().await.remove(id).is_some())
        }
    }

    fn request(method: Method, path: &str, body: &str) -> Request {
        let mut request = Request::new(Body::Text(body.to_owned()));
        *request.method_mut() = method;
        *request.uri_mut() = path.parse().unwrap_or_default();
        request
    }

    fn body(response: &Response<Body>) -> serde_json::Value {
        serde_json::from_slice(response.body().as_ref()).unwrap_or_default()
    }

    #[tokio::test]
    async fn health_reports_ok() -> Result<(), Error> {
        let response = handle(&MemoryStore::default(), request(Method::GET, "/health", "")).await?;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(&response)["status"], "ok");
        Ok(())
    }

    #[tokio::test]
    async fn items_round_trip_through_the_store() -> Result<(), Error> {
        let store = MemoryStore::default();
        let put = handle(
            &store,
            request(
                Method::PUT,
                "/items/abc-1",
                r#"{"name":"  Widget ","description":"blue"}"#,
            ),
        )
        .await?;
        assert_eq!(put.status(), StatusCode::OK);
        assert_eq!(body(&put)["name"], "Widget");

        let get = handle(&store, request(Method::GET, "/items/abc-1", "")).await?;
        assert_eq!(get.status(), StatusCode::OK);
        assert_eq!(body(&get)["description"], "blue");

        let delete = handle(&store, request(Method::DELETE, "/items/abc-1", "")).await?;
        assert_eq!(delete.status(), StatusCode::NO_CONTENT);

        let missing = handle(&store, request(Method::GET, "/items/abc-1", "")).await?;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        Ok(())
    }

    #[tokio::test]
    async fn bad_input_is_rejected_before_the_store() -> Result<(), Error> {
        let store = MemoryStore::default();
        let not_json = handle(&store, request(Method::PUT, "/items/a", "nope")).await?;
        assert_eq!(not_json.status(), StatusCode::BAD_REQUEST);

        let empty = handle(&store, request(Method::PUT, "/items/a", r#"{"name":"  "}"#)).await?;
        assert_eq!(empty.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let bad_id = handle(&store, request(Method::GET, "/items/not%20valid", "")).await?;
        assert_eq!(bad_id.status(), StatusCode::BAD_REQUEST);
        assert!(store.0.lock().await.is_empty());
        Ok(())
    }

    struct BrokenStore;

    impl Store for BrokenStore {
        async fn get(&self, _id: &str) -> Result<Option<Item>, StoreError> {
            Err(StoreError::Dynamo("boom".into()))
        }
        async fn put(&self, _item: Item) -> Result<(), StoreError> {
            Err(StoreError::Dynamo("boom".into()))
        }
        async fn delete(&self, _id: &str) -> Result<bool, StoreError> {
            Err(StoreError::Dynamo("boom".into()))
        }
    }

    #[tokio::test]
    async fn store_failures_become_500_without_leaking_details() -> Result<(), Error> {
        let get = handle(&BrokenStore, request(Method::GET, "/items/a", "")).await?;
        let put = handle(
            &BrokenStore,
            request(Method::PUT, "/items/a", r#"{"name":"x"}"#),
        )
        .await?;
        let delete = handle(&BrokenStore, request(Method::DELETE, "/items/a", "")).await?;
        for response in [get, put, delete] {
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(body(&response)["error"], "internal error");
        }
        Ok(())
    }

    #[tokio::test]
    async fn unknown_routes_and_methods_are_distinguished() -> Result<(), Error> {
        let store = MemoryStore::default();
        let route = handle(&store, request(Method::GET, "/nope", "")).await?;
        assert_eq!(route.status(), StatusCode::NOT_FOUND);
        let method = handle(&store, request(Method::POST, "/health", "")).await?;
        assert_eq!(method.status(), StatusCode::METHOD_NOT_ALLOWED);
        Ok(())
    }
}
