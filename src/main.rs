use std::{env, process};

use brain_mcp::{BrainMcpServer, BrainVault, MemoryAccessPolicy};
use rmcp::{ServiceExt, transport::stdio};

#[tokio::main]
async fn main() {
    let Some(vault_path) = env::var_os("OBSIDIAN_VAULT_PATH") else {
        eprintln!("OBSIDIAN_VAULT_PATH must point to the Brain vault");
        process::exit(2);
    };

    let vault = match BrainVault::open(vault_path) {
        Ok(vault) => vault,
        Err(error) => {
            eprintln!("failed to open Brain vault: {error}");
            process::exit(2);
        }
    };

    let memory_policy = MemoryAccessPolicy::from_env().unwrap_or_else(|error| {
        eprintln!("Could not load Brain memory access policy: {error}");
        process::exit(2);
    });
    let server = BrainMcpServer::with_memory_policy(vault, memory_policy);
    let service = match server.serve(stdio()).await {
        Ok(service) => service,
        Err(error) => {
            eprintln!("failed to start Brain MCP: {error}");
            process::exit(1);
        }
    };

    if let Err(error) = service.waiting().await {
        eprintln!("Brain MCP stopped with an error: {error}");
        process::exit(1);
    }
}
