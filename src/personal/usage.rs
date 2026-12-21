use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
};
use openlynx_control::Error;
use openlynx_usage::{
    GatewayUsageQuery, GatewayUsageReport, LocalUsageQuery, LocalUsageReport, UsageAgentId,
    time::{UsageWindow, now_unix_ms},
};
use serde::Deserialize;

use super::{Console, http::ApiError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LocalUsageParams {
    window: Option<String>,
    agent: Option<String>,
    utc_offset_minutes: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GatewayUsageParams {
    window: Option<String>,
    utc_offset_minutes: Option<i32>,
}

fn parse_window(raw: Option<&str>) -> Result<UsageWindow, Error> {
    match raw {
        None => Ok(UsageWindow::ThirtyDays),
        Some(value) => UsageWindow::parse(value)
            .ok_or(Error::InvalidResource("Use window=7d, 30d, month, or all.")),
    }
}

fn parse_offset(raw: Option<i32>) -> Result<i32, Error> {
    let offset = raw.unwrap_or(0);
    if !(-840..=840).contains(&offset) {
        return Err(Error::InvalidResource(
            "utc_offset_minutes must be between -840 and 840.",
        ));
    }
    Ok(offset)
}

pub(super) async fn local_agents(
    State(console): State<Arc<Console>>,
    query: Result<Query<LocalUsageParams>, QueryRejection>,
) -> Result<Json<LocalUsageReport>, ApiError> {
    let Query(params) = query.map_err(|_| {
        Error::InvalidResource(
            "Use window=7d|30d|month|all, optional agent, and utc_offset_minutes.",
        )
    })?;
    let window = parse_window(params.window.as_deref())?;
    let agent = match params.agent.as_deref().filter(|s| !s.trim().is_empty()) {
        None => None,
        Some(raw) => Some(
            UsageAgentId::from_str(raw)
                .map_err(|_| Error::InvalidResource("Unknown local agent identifier."))?,
        ),
    };
    let utc_offset_minutes = parse_offset(params.utc_offset_minutes)?;
    console.sync_agent_usage().await?;
    let since_hour_ms = window.since_ms_with_margin(now_unix_ms(), utc_offset_minutes);
    let sources = console.database.agent_usage_sources().await?;
    let rows = console.database.agent_usage_hourly(since_hour_ms).await?;
    let active_claims = console.database.active_agent_usage_claims().await?;
    let report = openlynx_usage::build_local_usage(
        &rows,
        &sources,
        &active_claims,
        &LocalUsageQuery {
            window,
            agent,
            utc_offset_minutes,
        },
    );
    Ok(Json(report))
}

pub(super) async fn gateway(
    State(console): State<Arc<Console>>,
    query: Result<Query<GatewayUsageParams>, QueryRejection>,
) -> Result<Json<GatewayUsageReport>, ApiError> {
    let Query(params) = query.map_err(|_| {
        Error::InvalidResource("Use window=7d|30d|month|all and optional utc_offset_minutes.")
    })?;
    let window = parse_window(params.window.as_deref())?;
    let utc_offset_minutes = parse_offset(params.utc_offset_minutes)?;
    let since_hour_ms = window.since_ms_with_margin(now_unix_ms(), utc_offset_minutes);
    let rows = console.database.usage_hourly(since_hour_ms).await?;

    let aliases = {
        let state = console.state.lock().await;
        let mut map = BTreeMap::new();
        for model in &state.config.models {
            if let Some(alias) = model.alias.as_deref().filter(|a| !a.trim().is_empty()) {
                map.insert(alias.to_string(), model.id.clone());
            }
        }
        map
    };

    let report = openlynx_usage::build_gateway_usage(
        &rows,
        &aliases,
        &GatewayUsageQuery {
            window,
            utc_offset_minutes,
        },
    );
    Ok(Json(report))
}
