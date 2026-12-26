fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match pannext_lib::ai::mcp::parse_args(&argv) {
        Ok(None) => {
            if argv.iter().any(|a| a == "-V" || a == "--version") {
                println!("{}", env!("CARGO_PKG_VERSION"));
            } else {
                print!("{}", pannext_lib::ai::mcp::MCP_HELP);
            }
            return;
        }
        Err(e) => {
            eprintln!("ERROR [{}] {}", e.code, e.message);
            std::process::exit(e.exit_code);
        }
        Ok(Some(data_dir)) => {
            let ctx = tauri::async_runtime::block_on(pannext_lib::ai::AiContext::open(Some(data_dir)));
            tauri::async_runtime::block_on(pannext_lib::ai::mcp::serve_stdio(ctx));
        }
    }
}
