//! The sheet-canvas engine: the shared canvas engine with the sheet module.

use std::sync::Arc;

use canvas_engine::{Engine, EngineConfig, Fonts};
use sheet_canvas::SheetModule;

/// The port tried first for the canvas page.
const DEFAULT_PORT: u16 = 4419;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let build = option_env!("SHEET_CANVAS_BUILD").unwrap_or("dev");
    let mut config =
        EngineConfig::from_env("sheet-canvas", env!("CARGO_PKG_VERSION"), build, DEFAULT_PORT);
    config.instructions = sheet_canvas::INSTRUCTIONS.to_string();
    if config.web_dir.is_none() {
        // In the plugin, the canvas page sits beside the binary: scripts/../web.
        config.web_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.parent()?.join("web")))
            .filter(|web| web.join("index.html").is_file());
    }
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("hook") {
        let event = args.next().unwrap_or_default();
        sheet_canvas::hooks::main(&event, &config.root, config.web_dir.as_deref());
        return Ok(());
    }
    let module = Arc::new(SheetModule::new(&config));
    let engine = Engine::new(config, vec![module], Fonts::default())?;
    canvas_engine::run(engine).await
}
