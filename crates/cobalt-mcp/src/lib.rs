//! Cobalt's MCP server (`docs/design/mcp_server.md`).
//!
//! A coding agent starts `cobalt mcp` ([`run`]), which speaks MCP over standard input and output.
//! It holds no rules and no credentials: it hands each tool call to the running Cobalt over a pipe
//! only this user can open ([`pipe`]), in the small format of [`wire`]. The app's side, with the
//! rules, is `cobalt_workbench::agents`.

pub mod pipe;
pub mod server;
pub mod tools;
pub mod wire;

pub use server::run;
