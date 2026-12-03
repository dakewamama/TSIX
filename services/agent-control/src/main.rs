use std::{env, io, path::Path};

use axum::{
    http::{header, StatusCode},
    routing::get,
    Json, Router,
};
use serde::Serialize;
use sqlx_core::migrate::Migrator;
use sqlx_postgres::PgPoolOptions;
use tokio::net::TcpListener;
use utoipa::{OpenApi, ToSchema};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum HealthStatus {
    Ok,
}

#[derive(Serialize, ToSchema)]
struct Health {
    #[schema(inline)]
    status: HealthStatus,
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "TSIX Agent Controls API",
        version = "0.1.0",
        description = "Agent registration, policy, inspection, approvals and execution.",
        contact(name = "TSIX Team 6", url = "https://github.com/dakewamama/TSIX"),
        license(name = "UNLICENSED", identifier = "UNLICENSED"),
    ),
    servers((url = "http://localhost:8081", description = "Local Compose stack")),
    security(),
    tags((name = "health", description = "Service health")),
    paths(health, openapi),
    components(schemas(Health)),
)]
struct Api;

/// Liveness check
///
/// Returns ok when the process is up. Does not check dependencies.
#[utoipa::path(
    get, path = "/healthz", operation_id = "getHealth", tag = "health",
    responses((status = 200, description = "The service is up", body = Health)),
)]
async fn health() -> Json<Health> {
    Json(Health {
        status: HealthStatus::Ok,
    })
}

/// OpenAPI contract
///
/// Returns the OpenAPI contract for this service.
#[utoipa::path(
    get, path = "/openapi.yaml", operation_id = "getOpenApi", tag = "health",
    responses((status = 200, description = "The OpenAPI contract", body = String, content_type = "application/yaml")),
)]
async fn openapi() -> Result<([(header::HeaderName, &'static str); 1], String), StatusCode> {
    let spec = Api::openapi()
        .to_yaml()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(([(header::CONTENT_TYPE, "application/yaml")], spec))
}

fn app() -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/openapi.yaml", get(openapi))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = env::var("AGENT_CONTROL_ADDR").unwrap_or_else(|_| "0.0.0.0:8081".into());
    let database_url = env::var("AGENT_CONTROL_DATABASE_URL")?;
    let migration_dir = env::var("AGENT_CONTROL_MIGRATIONS_DIR")
        .unwrap_or_else(|_| "services/agent-control/migrations".into());
    let migrator = Migrator::new(Path::new(&migration_dir)).await?;
    let db = PgPoolOptions::new()
        .connect(&database_url)
        .await
        .map_err(|_| io::Error::other("could not connect to the Agent Control database"))?;
    migrator.run(&db).await?;
    let listener = TcpListener::bind(&addr).await?;
    eprintln!("agent-control listening on {}", listener.local_addr()?);
    axum::serve(listener, app()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpStream,
        time::Duration,
    };

    async fn get_path(path: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async { axum::serve(listener, app()).await.unwrap() });
        let response = tokio::task::spawn_blocking(move || {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        })
        .await
        .unwrap();
        server.abort();
        response
    }

    #[tokio::test]
    async fn liveness_responds_without_a_database() {
        let response = get_path("/healthz").await;
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 "));
        assert!(headers.contains("\r\ncontent-type: application/json\r\n"));
        assert_eq!(body, r#"{"status":"ok"}"#);
    }

    #[tokio::test]
    async fn served_openapi_matches_the_contract_and_annotated_handlers() {
        let response = get_path("/openapi.yaml").await;
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 "));
        assert!(headers.contains("\r\ncontent-type: application/yaml\r\n"));
        let contract = include_str!("../../../contracts/openapi/agent-control.v1.yaml");
        assert_eq!(body, contract.replace("\r\n", "\n"));
    }
}
