//! Lists the brand kits a canvas would offer in this folder, as JSON. For checking an install by
//! hand, and for `engine/scripts/check-kit-install.sh`.

use canvas_engine::EngineConfig;
use canvas_engine::kits::{KitSearch, discover};

fn main() {
    let config = EngineConfig::from_env("find-kits", env!("CARGO_PKG_VERSION"), "dev", 0);
    let found = discover(&KitSearch::from_env(&config));
    println!("{}", serde_json::to_string_pretty(&found).expect("kits are plain data"));
}
