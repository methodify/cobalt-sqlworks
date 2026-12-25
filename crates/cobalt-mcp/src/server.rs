//! `cobalt mcp`: MCP over standard input and output, each call passed on to the app.

use crate::wire::{self, Call, Hello, Reply};
use crate::{pipe, tools};
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, InitializeRequestParams, InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::BufReader;

/// Said when no Cobalt answers.
pub const NOT_OPEN: &str = "Cobalt isn't listening. Ask the user to open Cobalt SQL Works, and to check that Settings > Agents > Let coding agents use Cobalt is on.";

#[derive(Clone)]
struct Server {
    address: String,
    session: uuid::Uuid,
    /// The agent's name, once it said it.
    agent: Arc<Mutex<Option<String>>>,
}

impl Server {
    fn hello(&self, call: Option<Call>) -> Hello {
        let agent = self.agent.lock().unwrap().clone().unwrap_or_else(|| "Unknown agent".into());
        Hello { protocol: wire::PROTOCOL, session: self.session, agent, call }
    }

    /// Later versions of MCP name the agent in every request, earlier ones when they connect.
    fn meet(&self, who: Option<Implementation>) {
        if let Some(who) = who {
            *self.agent.lock().unwrap() = Some(who.title.filter(|t| !t.trim().is_empty()).unwrap_or(who.name));
        }
    }

    async fn call(&self, call: Call) -> Reply {
        let refused = |text: String| Reply { ok: false, text };
        let mut pipe = match pipe::connect(&self.address).await {
            Ok(p) => BufReader::new(p),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return refused(format!("Cobalt can't be reached: {e}.")),
            Err(_) => return refused(NOT_OPEN.into()),
        };
        if let Err(e) = wire::write(pipe.get_mut(), &self.hello(Some(call))).await {
            return refused(format!("Cobalt can't be reached: {e}."));
        }
        match wire::read::<Reply, _>(&mut pipe).await {
            Ok(Some(r)) => r,
            _ => refused("Cobalt closed the connection before it answered. The user may have closed Cobalt or stopped agents in it.".into()),
        }
    }

    /// Keep one connection open, so that the app knows the agent is there.
    async fn stay(self) {
        loop {
            if self.agent.lock().unwrap().is_some() {
                if let Ok(p) = pipe::connect(&self.address).await {
                    let mut p = BufReader::new(p);
                    if wire::write(p.get_mut(), &self.hello(None)).await.is_ok() {
                        // nothing comes, until the app goes away
                        let _ = wire::read::<Reply, _>(&mut p).await;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let mut me = Implementation::new("cobalt", env!("CARGO_PKG_VERSION"));
        me.title = Some("Cobalt SQL Works".into());
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(me).with_instructions(tools::INSTRUCTIONS)
    }

    async fn initialize(&self, request: InitializeRequestParams, context: RequestContext<RoleServer>) -> Result<InitializeResult, ErrorData> {
        self.meet(Some(request.client_info.clone()));
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        self.meet(context.client_info());
        Ok(ListToolsResult::with_all_items(tools::all()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools::all().into_iter().find(|t| t.name == name)
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        self.meet(context.client_info());
        if self.get_tool(&request.name).is_none() {
            return Err(ErrorData::invalid_params(format!("There is no tool named {}.", request.name), None));
        }
        let call = Call { tool: request.name.to_string(), args: request.arguments.unwrap_or_default() };
        let reply = tokio::select! {
            r = self.call(call) => r,
            // dropping the connection stops the query
            _ = context.ct.cancelled() => Reply { ok: false, text: "Cancelled.".into() },
        };
        let content = vec![ContentBlock::text(reply.text)];
        Ok(if reply.ok { CallToolResult::success(content) } else { CallToolResult::error(content) }.into())
    }
}

/// Serve the agent that started this process, until it goes away. Returns the exit code.
pub fn run(data_dir: &Path) -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("cobalt mcp: {e}");
            return 1;
        }
    };
    let server = Server { address: pipe::address(data_dir), session: uuid::Uuid::new_v4(), agent: Default::default() };
    rt.block_on(async {
        tokio::spawn(server.clone().stay());
        match server.serve(rmcp::transport::stdio()).await {
            Ok(running) => match running.waiting().await {
                Ok(_) => 0,
                Err(e) => {
                    eprintln!("cobalt mcp: {e}");
                    1
                }
            },
            Err(e) => {
                eprintln!("cobalt mcp: {e}");
                1
            }
        }
    })
}
