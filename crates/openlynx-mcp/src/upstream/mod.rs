//! Upstream MCP transport dispatch (Streamable HTTP and local stdio).
mod http;
mod progress;
pub(crate) mod stdio;

use crate::config::{Config, Server, Transport};
use axum::http::HeaderMap;
use rmcp::{RoleServer, model::*, service::RequestContext};
use std::sync::Arc;
use tokio::time::Instant;

pub(crate) enum Operation {
    List(Option<PaginatedRequestParams>),
    Call(CallToolRequestParams, HeaderMap),
}

pub(crate) async fn run(
    http_client: reqwest::Client,
    config: Arc<Config>,
    server: Server,
    stdio_worker: Option<stdio::WorkerHandle>,
    operation: Operation,
    context: RequestContext<RoleServer>,
    deadline: Instant,
) -> Result<ServerResult, ErrorData> {
    match server.transport {
        Transport::Http => {
            http::run(http_client, config, server, operation, context, deadline).await
        }
        Transport::Stdio => {
            let Some(worker) = stdio_worker else {
                return Err(crate::error::upstream());
            };
            stdio::run(config, server, worker, operation, context, deadline).await
        }
    }
}

pub(crate) fn filter_allowed_tools(server: &Server, result: &mut ListToolsResult) {
    result.cache_scope = Some(CacheScope::Private);
    result.tools.retain(|tool| {
        server
            .allowed_tools
            .iter()
            .any(|name| name == tool.name.as_ref())
    });
}

pub(crate) fn is_tool_allowed(server: &Server, name: &str) -> bool {
    server.allowed_tools.iter().any(|allowed| allowed == name)
}
