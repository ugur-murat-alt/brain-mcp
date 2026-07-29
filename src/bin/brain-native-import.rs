use std::{env, path::PathBuf, process};

use brain_mcp::native_store::NativeGraphStore;

fn main() {
    let Some(source) = env::var_os("OBSIDIAN_VAULT_PATH") else {
        eprintln!("OBSIDIAN_VAULT_PATH must point to the Markdown import source");
        process::exit(2);
    };
    let state = env::var_os("BRAIN_NATIVE_STORE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("XDG_DATA_HOME").map(|path| PathBuf::from(path).join("brain-mcp/native"))
        })
        .or_else(|| {
            env::var_os("HOME")
                .map(|path| PathBuf::from(path).join(".local/share/brain-mcp/native"))
        })
        .unwrap_or_else(|| PathBuf::from(".brain-mcp-native"));

    let store = match NativeGraphStore::open(state) {
        Ok(store) => store,
        Err(error) => {
            eprintln!("failed to open native graph store: {error}");
            process::exit(2);
        }
    };
    match store.import_markdown(source) {
        Ok(result) => println!(
            "{}",
            serde_json::json!({
                "nodes": result.nodes,
                "resolved_edges": result.resolved_edges,
            })
        ),
        Err(error) => {
            eprintln!("native graph import failed: {error}");
            process::exit(1);
        }
    }
}
