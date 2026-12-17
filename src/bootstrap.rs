use crate::gateway::GatewayRuntime;
use async_trait::async_trait;
use openlynx_kernel::{Candidate, Component, Context, Host, Lifecycle};
use openlynx_limit::ConcurrencyLimit;
use openlynx_mcp::StdioLifecycle;
use openlynx_model::{Runtime as LlmRuntime, runtime::SharedResources};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

struct McpStdioComponent(StdioLifecycle);

#[async_trait]
impl Lifecycle for McpStdioComponent {
    async fn start(&mut self, _context: &Context) -> Result<(), String> {
        self.0.activate();
        Ok(())
    }

    fn begin_stop(&mut self) {
        self.0.begin_stop();
    }

    async fn wait_stopped(&mut self, context: &Context) -> Result<(), String> {
        self.0
            .wait_stopped(context.deadline, context.cancellation.clone())
            .await
    }
}

/// Process-owned state shared across every active gateway generation.
pub(crate) struct Application {
    concurrency: ConcurrencyLimit,
    llm: SharedResources,
}
impl Application {
    pub(crate) fn new(concurrency: usize) -> anyhow::Result<Self> {
        Ok(Self {
            concurrency: ConcurrencyLimit::new(concurrency)?,
            llm: Default::default(),
        })
    }
    pub(crate) fn candidate(
        &self,
        version: impl Into<String>,
        compiled: openlynx_config::gateway::Compiled,
    ) -> anyhow::Result<Candidate<GatewayRuntime>> {
        let keys = Arc::new(compiled.keys);
        let mcp = openlynx_mcp::Runtime::new(compiled.mcp, keys.clone(), self.concurrency.clone())?;
        let components = mcp
            .stdio_workers()
            .into_iter()
            .map(|worker| Component {
                id: format!("mcp/stdio/{}", worker.id()),
                after: Vec::new(),
                lifecycle: Box::new(McpStdioComponent(worker)),
            })
            .collect();
        let llm = LlmRuntime::with_policies(
            compiled.llm,
            keys,
            self.concurrency.clone(),
            compiled.options,
            self.llm.clone(),
            compiled.llm_policies,
        )?;
        Ok(Candidate {
            version: version.into(),
            fingerprint: None,
            value: GatewayRuntime { llm, mcp },
            components,
        })
    }
}

pub(crate) async fn activate(
    host: &Host<GatewayRuntime>,
    candidate: Candidate<GatewayRuntime>,
) -> anyhow::Result<()> {
    host.activate(
        candidate,
        Context {
            deadline: Instant::now() + Duration::from_secs(10),
            cancellation: CancellationToken::new(),
        },
    )
    .await?;
    Ok(())
}
