mod agents;
mod cache;
mod pricing;
pub mod time;

pub use agents::{LocalUsageSyncPlan, PARSER_VERSION, plan_local_usage_sync};
pub use cache::UsageEnv;
use openlynx_control::personal::activity::{
    AgentUsageHourlyRow, AgentUsageSource, LogKind, UsageHourlyRow,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::str::FromStr;
use time::{UsageWindow, format_day, local_day_index, now_unix_ms};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum UsageAgentId {
    #[serde(rename = "claude-code")]
    ClaudeCode,
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "antigravity")]
    Antigravity,
    #[serde(rename = "opencode")]
    OpenCode,
    #[serde(rename = "cline")]
    Cline,
    #[serde(rename = "openclaw")]
    OpenClaw,
    #[serde(rename = "deepseek-harness")]
    DeepSeekHarness,
}

impl UsageAgentId {
    pub const ALL: [Self; 7] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Antigravity,
        Self::OpenCode,
        Self::Cline,
        Self::OpenClaw,
        Self::DeepSeekHarness,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Cline => "cline",
            Self::OpenClaw => "openclaw",
            Self::DeepSeekHarness => "deepseek-harness",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::OpenCode => "OpenCode",
            Self::Cline => "Cline",
            Self::OpenClaw => "OpenClaw",
            Self::DeepSeekHarness => "DeepSeek Harness",
        }
    }
}

impl fmt::Display for UsageAgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UsageAgentId {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "claude-code" => Ok(Self::ClaudeCode),
            "codex" => Ok(Self::Codex),
            "antigravity" => Ok(Self::Antigravity),
            "opencode" => Ok(Self::OpenCode),
            "cline" => Ok(Self::Cline),
            "openclaw" => Ok(Self::OpenClaw),
            "deepseek-harness" => Ok(Self::DeepSeekHarness),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalUsageQuery {
    pub window: UsageWindow,
    pub agent: Option<UsageAgentId>,
    pub utc_offset_minutes: i32,
}

#[derive(Debug, Clone)]
pub struct GatewayUsageQuery {
    pub window: UsageWindow,
    pub utc_offset_minutes: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageSummary {
    pub turns: u64,
    pub active_days: u64,
    pub uncached_input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_hit_rate: f64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyPoint {
    pub date: String,
    pub turns: u64,
    pub uncached_input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentBreakdown {
    pub id: UsageAgentId,
    pub name: String,
    pub turns: u64,
    pub uncached_input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_hit_rate: f64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelBreakdown {
    pub model: String,
    pub turns: u64,
    pub uncached_input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_hit_rate: f64,
    pub estimated_cost_usd: f64,
    pub priced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalUsageReport {
    pub window: UsageWindow,
    pub agent: Option<UsageAgentId>,
    pub detected_agents: Vec<UsageAgentId>,
    pub summary: UsageSummary,
    pub daily: Vec<DailyPoint>,
    pub by_agent: Vec<AgentBreakdown>,
    pub by_model: Vec<ModelBreakdown>,
    pub unpriced_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayUsageReport {
    pub window: UsageWindow,
    pub summary: GatewaySummary,
    pub daily: Vec<DailyPoint>,
    pub by_model: Vec<ModelBreakdown>,
    pub unpriced_models: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GatewaySummary {
    pub requests: u64,
    pub succeeded: u64,
    pub requests_with_usage: u64,
    pub mcp_requests: u64,
    pub active_days: u64,
    pub uncached_input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_hit_rate: f64,
    pub estimated_cost_usd: f64,
}

#[derive(Default)]
struct BucketTotals {
    turns: u64,
    uncached_input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    total: u64,
    cost_usd: f64,
    priced: bool,
}

impl BucketTotals {
    fn add(
        &mut self,
        turns: u64,
        uncached_input: u64,
        cache_read: u64,
        cache_write: u64,
        output: u64,
        total: u64,
        cost_usd: f64,
        priced: bool,
    ) {
        self.turns = self.turns.saturating_add(turns);
        self.uncached_input = self.uncached_input.saturating_add(uncached_input);
        self.cache_read = self.cache_read.saturating_add(cache_read);
        self.cache_write = self.cache_write.saturating_add(cache_write);
        self.output = self.output.saturating_add(output);
        self.total = self.total.saturating_add(total);
        self.cost_usd += cost_usd;
        self.priced |= priced;
    }

    fn cache_hit_rate(&self) -> f64 {
        let total_input = self
            .uncached_input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write);
        if total_input == 0 {
            0.0
        } else {
            self.cache_read as f64 / total_input as f64
        }
    }
}

pub fn build_local_usage(
    rows: &[AgentUsageHourlyRow],
    sources: &[AgentUsageSource],
    active_claims: &[(String, String)],
    query: &LocalUsageQuery,
) -> LocalUsageReport {
    let mut claude_sessions = HashSet::new();
    for src in sources {
        if let Ok(agent) = UsageAgentId::from_str(&src.agent)
            && agent == UsageAgentId::ClaudeCode
            && let Ok(sessions) = serde_json::from_str::<Vec<String>>(&src.sessions)
        {
            claude_sessions.extend(sessions);
        }
    }

    let mut detected_set = HashSet::new();
    for (agent_str, claim_session) in active_claims {
        let Ok(agent) = UsageAgentId::from_str(agent_str) else {
            continue;
        };
        if agent == UsageAgentId::OpenCode
            && !claim_session.is_empty()
            && claude_sessions.contains(claim_session)
        {
            continue;
        }
        detected_set.insert(agent);
    }

    let now_ms = now_unix_ms();
    let (start_day, end_day) = query.window.day_bounds(now_ms, query.utc_offset_minutes);

    let mut summary_totals = BucketTotals::default();
    let mut daily_map: BTreeMap<i64, BucketTotals> = BTreeMap::new();
    let mut agent_map: BTreeMap<&'static str, (UsageAgentId, BucketTotals)> = BTreeMap::new();
    let mut model_map: BTreeMap<String, BucketTotals> = BTreeMap::new();
    let mut unpriced_set = BTreeSet::new();
    let mut active_days_set = BTreeSet::new();

    for row in rows {
        let Ok(agent) = UsageAgentId::from_str(&row.agent) else {
            continue;
        };
        if agent == UsageAgentId::OpenCode
            && !row.claim_session.is_empty()
            && claude_sessions.contains(&row.claim_session)
        {
            continue;
        }
        let turns = u64::try_from(row.turns).unwrap_or(0);
        let uncached_input = u64::try_from(row.uncached_input_tokens).unwrap_or(0);
        let cache_read = u64::try_from(row.cache_read_tokens).unwrap_or(0);
        let cache_write = u64::try_from(row.cache_write_tokens).unwrap_or(0);
        let output = u64::try_from(row.output_tokens).unwrap_or(0);
        let total = uncached_input
            .saturating_add(cache_read)
            .saturating_add(cache_write)
            .saturating_add(output);
        if turns > 0 || total > 0 {
            detected_set.insert(agent);
        }
        if query.agent.is_some_and(|filter| agent != filter) {
            continue;
        }
        let day = local_day_index(row.hour_ms, query.utc_offset_minutes);
        if start_day.is_some_and(|start| day < start) || day > end_day {
            continue;
        }
        let provider_hint =
            (!row.provider_hint.trim().is_empty()).then_some(row.provider_hint.as_str());
        let stored_cost =
            (row.stored_cost_nanos > 0).then_some(row.stored_cost_nanos as f64 / 1_000_000_000.0);

        let (cost, priced) = pricing::price_tokens(
            &row.model,
            provider_hint,
            None,
            uncached_input,
            cache_read,
            cache_write,
            output,
            stored_cost,
        );
        if !priced && total > 0 {
            unpriced_set.insert(row.model.clone());
        }
        if turns > 0 {
            active_days_set.insert(day);
        }

        summary_totals.add(
            turns,
            uncached_input,
            cache_read,
            cache_write,
            output,
            total,
            cost,
            priced,
        );
        daily_map.entry(day).or_default().add(
            turns,
            uncached_input,
            cache_read,
            cache_write,
            output,
            total,
            cost,
            priced,
        );
        agent_map
            .entry(agent.as_str())
            .or_insert_with(|| (agent, BucketTotals::default()))
            .1
            .add(
                turns,
                uncached_input,
                cache_read,
                cache_write,
                output,
                total,
                cost,
                priced,
            );
        model_map.entry(row.model.clone()).or_default().add(
            turns,
            uncached_input,
            cache_read,
            cache_write,
            output,
            total,
            cost,
            priced,
        );
    }

    let detected_agents: Vec<UsageAgentId> = UsageAgentId::ALL
        .into_iter()
        .filter(|id| detected_set.contains(id))
        .collect();
    let daily = build_daily_series(start_day, end_day, &daily_map);

    let mut by_agent: Vec<AgentBreakdown> = agent_map
        .into_values()
        .map(|(id, b)| AgentBreakdown {
            id,
            name: id.display_name().to_string(),
            turns: b.turns,
            uncached_input_tokens: b.uncached_input,
            cache_read_tokens: b.cache_read,
            cache_write_tokens: b.cache_write,
            output_tokens: b.output,
            total_tokens: b.total,
            cache_hit_rate: b.cache_hit_rate(),
            estimated_cost_usd: b.cost_usd,
        })
        .collect();
    by_agent.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.name.cmp(&b.name))
    });

    let by_model = build_model_list(model_map);

    LocalUsageReport {
        window: query.window,
        agent: query.agent,
        detected_agents,
        summary: UsageSummary {
            turns: summary_totals.turns,
            active_days: active_days_set.len() as u64,
            uncached_input_tokens: summary_totals.uncached_input,
            cache_read_tokens: summary_totals.cache_read,
            cache_write_tokens: summary_totals.cache_write,
            output_tokens: summary_totals.output,
            total_tokens: summary_totals.total,
            cache_hit_rate: summary_totals.cache_hit_rate(),
            estimated_cost_usd: summary_totals.cost_usd,
        },
        daily,
        by_agent,
        by_model,
        unpriced_models: unpriced_set.into_iter().collect(),
    }
}

pub fn build_gateway_usage(
    rows: &[UsageHourlyRow],
    aliases: &BTreeMap<String, String>,
    query: &GatewayUsageQuery,
) -> GatewayUsageReport {
    let now_ms = now_unix_ms();
    let (start_day, end_day) = query.window.day_bounds(now_ms, query.utc_offset_minutes);

    let mut summary_totals = BucketTotals::default();
    let mut succeeded: u64 = 0;
    let mut requests_with_usage: u64 = 0;
    let mut mcp_requests: u64 = 0;
    let mut daily_map: BTreeMap<i64, BucketTotals> = BTreeMap::new();
    let mut model_map: BTreeMap<String, BucketTotals> = BTreeMap::new();
    let mut unpriced_set = BTreeSet::new();
    let mut active_days_set = BTreeSet::new();

    for row in rows {
        let day = local_day_index(row.hour_ms, query.utc_offset_minutes);
        if start_day.is_some_and(|start| day < start) || day > end_day {
            continue;
        }
        let reqs = u64::try_from(row.requests).unwrap_or(0);
        let ok = u64::try_from(row.succeeded).unwrap_or(0);
        let with_usage = u64::try_from(row.requests_with_usage).unwrap_or(0);

        if row.kind == LogKind::Mcp {
            mcp_requests = mcp_requests.saturating_add(reqs);
            continue;
        }

        succeeded = succeeded.saturating_add(ok);
        requests_with_usage = requests_with_usage.saturating_add(with_usage);

        let raw_input = u64::try_from(row.input_tokens).unwrap_or(0);
        let cache_read = u64::try_from(row.cache_read_tokens).unwrap_or(0);
        let cache_write = u64::try_from(row.cache_write_tokens).unwrap_or(0);
        // In OpenLynx IR, input_tokens (prompt_tokens) includes cache_read + cache_write.
        let uncached_input = raw_input.saturating_sub(cache_read.saturating_add(cache_write));
        let output = u64::try_from(row.output_tokens).unwrap_or(0);
        let total = u64::try_from(row.total_tokens).unwrap_or(0);

        let model_name = row.model.trim();
        if model_name.is_empty() {
            continue;
        }
        let (cost, priced) = pricing::price_tokens(
            model_name,
            None,
            Some(aliases),
            uncached_input,
            cache_read,
            cache_write,
            output,
            None,
        );
        if !priced && total > 0 && model_name != "unknown" {
            unpriced_set.insert(model_name.to_string());
        }
        if reqs > 0 {
            active_days_set.insert(day);
        }

        summary_totals.add(
            reqs,
            uncached_input,
            cache_read,
            cache_write,
            output,
            total,
            cost,
            priced,
        );
        daily_map.entry(day).or_default().add(
            reqs,
            uncached_input,
            cache_read,
            cache_write,
            output,
            total,
            cost,
            priced,
        );
        model_map.entry(model_name.to_string()).or_default().add(
            reqs,
            uncached_input,
            cache_read,
            cache_write,
            output,
            total,
            cost,
            priced,
        );
    }

    let daily = build_daily_series(start_day, end_day, &daily_map);
    let by_model = build_model_list(model_map);

    GatewayUsageReport {
        window: query.window,
        summary: GatewaySummary {
            requests: summary_totals.turns,
            succeeded,
            requests_with_usage,
            mcp_requests,
            active_days: active_days_set.len() as u64,
            uncached_input_tokens: summary_totals.uncached_input,
            cache_read_tokens: summary_totals.cache_read,
            cache_write_tokens: summary_totals.cache_write,
            output_tokens: summary_totals.output,
            total_tokens: summary_totals.total,
            cache_hit_rate: summary_totals.cache_hit_rate(),
            estimated_cost_usd: summary_totals.cost_usd,
        },
        daily,
        by_model,
        unpriced_models: unpriced_set.into_iter().collect(),
    }
}

fn build_daily_series(
    start_day: Option<i64>,
    end_day: i64,
    daily_map: &BTreeMap<i64, BucketTotals>,
) -> Vec<DailyPoint> {
    let range_start = start_day.or_else(|| daily_map.keys().next().copied());
    let Some(first) = range_start else {
        return Vec::new();
    };
    let last = end_day.max(first);
    (first..=last)
        .map(|day| {
            let b = daily_map.get(&day);
            DailyPoint {
                date: format_day(day),
                turns: b.map_or(0, |v| v.turns),
                uncached_input_tokens: b.map_or(0, |v| v.uncached_input),
                cache_read_tokens: b.map_or(0, |v| v.cache_read),
                cache_write_tokens: b.map_or(0, |v| v.cache_write),
                output_tokens: b.map_or(0, |v| v.output),
                total_tokens: b.map_or(0, |v| v.total),
                estimated_cost_usd: b.map_or(0.0, |v| v.cost_usd),
            }
        })
        .collect()
}

fn build_model_list(model_map: BTreeMap<String, BucketTotals>) -> Vec<ModelBreakdown> {
    let mut list: Vec<ModelBreakdown> = model_map
        .into_iter()
        .map(|(model, b)| {
            let cache_hit_rate = b.cache_hit_rate();
            ModelBreakdown {
                model,
                turns: b.turns,
                uncached_input_tokens: b.uncached_input,
                cache_read_tokens: b.cache_read,
                cache_write_tokens: b.cache_write,
                output_tokens: b.output,
                total_tokens: b.total,
                cache_hit_rate,
                estimated_cost_usd: b.cost_usd,
                priced: b.priced,
            }
        })
        .collect();
    list.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.model.cmp(&b.model))
    });
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_usage_subtracts_cached_tokens_and_resolves_aliases() {
        let now = now_unix_ms();
        let hour_ms = now.div_euclid(3_600_000) * 3_600_000;
        let rows = vec![
            UsageHourlyRow {
                hour_ms,
                kind: LogKind::Model,
                model: "team/assistant".to_string(),
                requests: 2,
                succeeded: 2,
                requests_with_usage: 2,
                input_tokens: 1_000_000,
                output_tokens: 100_000,
                total_tokens: 1_100_000,
                cache_read_tokens: 800_000,
                cache_write_tokens: 0,
            },
            UsageHourlyRow {
                hour_ms,
                kind: LogKind::Mcp,
                model: "local_fs".to_string(),
                requests: 3,
                succeeded: 3,
                requests_with_usage: 0,
                input_tokens: 0,
                output_tokens: 0,
                total_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            },
        ];
        let mut aliases = BTreeMap::new();
        aliases.insert(
            "team/assistant".to_string(),
            "openai/gpt-5.4-mini".to_string(),
        );

        let report = build_gateway_usage(
            &rows,
            &aliases,
            &GatewayUsageQuery {
                window: UsageWindow::SevenDays,
                utc_offset_minutes: 0,
            },
        );
        assert_eq!(report.summary.requests, 2);
        assert_eq!(report.summary.mcp_requests, 3);
        assert_eq!(report.summary.uncached_input_tokens, 200_000);
        assert_eq!(report.summary.cache_read_tokens, 800_000);
        assert_eq!(report.summary.output_tokens, 100_000);
        assert_eq!(report.summary.total_tokens, 1_100_000);
        assert!((report.summary.cache_hit_rate - 0.8).abs() < 1e-9);
        assert!(report.summary.estimated_cost_usd > 0.0);
        assert!(report.unpriced_models.is_empty());
        assert_eq!(report.daily.len(), 7);
    }

    #[test]
    fn gateway_usage_ignores_unattributed_empty_model_rows() {
        let now = now_unix_ms();
        let hour_ms = now.div_euclid(3_600_000) * 3_600_000;
        let rows = vec![
            UsageHourlyRow {
                hour_ms,
                kind: LogKind::Model,
                model: String::new(),
                requests: 2,
                succeeded: 0,
                requests_with_usage: 0,
                input_tokens: 0,
                output_tokens: 0,
                total_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            },
            UsageHourlyRow {
                hour_ms,
                kind: LogKind::Model,
                model: "gpt-5.4-mini".to_string(),
                requests: 1,
                succeeded: 1,
                requests_with_usage: 1,
                input_tokens: 31,
                output_tokens: 45,
                total_tokens: 76,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            },
        ];

        let report = build_gateway_usage(
            &rows,
            &BTreeMap::new(),
            &GatewayUsageQuery {
                window: UsageWindow::SevenDays,
                utc_offset_minutes: 0,
            },
        );
        assert_eq!(report.summary.requests, 1);
        assert_eq!(report.summary.succeeded, 1);
        assert_eq!(report.by_model.len(), 1);
        assert_eq!(report.by_model[0].model, "gpt-5.4-mini");
        assert!(report.unpriced_models.is_empty());
    }

    #[test]
    fn local_usage_deduplicates_claimed_opencode_and_retains_deleted_sources() {
        let now = now_unix_ms();
        let hour_ms = now.div_euclid(3_600_000) * 3_600_000;
        let sources = vec![
            AgentUsageSource {
                source_key: "/tmp/claude-s1.jsonl".into(),
                agent: "claude-code".into(),
                mtime_ns: 1,
                size_bytes: 100,
                wal_mtime_ns: 0,
                wal_size_bytes: 0,
                parser_version: 1,
                sessions: r#"["s1"]"#.into(),
            },
            AgentUsageSource {
                source_key: "/tmp/empty-cline.json".into(),
                agent: "cline".into(),
                mtime_ns: 1,
                size_bytes: 2,
                wal_mtime_ns: 0,
                wal_size_bytes: 0,
                parser_version: PARSER_VERSION,
                sessions: "[]".into(),
            },
        ];
        let rows = vec![
            AgentUsageHourlyRow {
                hour_ms,
                agent: "claude-code".into(),
                model: "claude-haiku-4-5".into(),
                provider_hint: "anthropic".into(),
                claim_session: String::new(),
                turns: 1,
                uncached_input_tokens: 100,
                cache_read_tokens: 20,
                cache_write_tokens: 0,
                output_tokens: 25,
                stored_cost_nanos: 0,
            },
            AgentUsageHourlyRow {
                hour_ms,
                agent: "opencode".into(),
                model: "claude-haiku-4-5".into(),
                provider_hint: "claude-agent".into(),
                claim_session: "s1".into(),
                turns: 1,
                uncached_input_tokens: 100,
                cache_read_tokens: 20,
                cache_write_tokens: 0,
                output_tokens: 25,
                stored_cost_nanos: 0,
            },
        ];
        let active_claims = vec![
            ("claude-code".into(), String::new()),
            ("codex".into(), String::new()),
            ("opencode".into(), "s1".into()),
        ];

        let report = build_local_usage(
            &rows,
            &sources,
            &active_claims,
            &LocalUsageQuery {
                window: UsageWindow::SevenDays,
                agent: None,
                utc_offset_minutes: 0,
            },
        );
        assert_eq!(report.summary.turns, 1);
        assert_eq!(report.summary.total_tokens, 145);
        assert_eq!(report.by_agent.len(), 1);
        assert_eq!(report.by_agent[0].id, UsageAgentId::ClaudeCode);
        assert_eq!(
            report.detected_agents,
            vec![UsageAgentId::ClaudeCode, UsageAgentId::Codex]
        );
    }

    #[test]
    fn usage_agent_id_serde_matches_as_str_and_from_str() {
        for id in UsageAgentId::ALL {
            assert_eq!(
                serde_json::to_value(id).unwrap(),
                serde_json::Value::String(id.as_str().to_string())
            );
            let parsed: UsageAgentId =
                serde_json::from_str(&format!("\"{}\"", id.as_str())).unwrap();
            assert_eq!(parsed, id);
            assert_eq!(UsageAgentId::from_str(id.as_str()), Ok(id));
        }
    }
}
