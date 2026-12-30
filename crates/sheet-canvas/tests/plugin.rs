//! The skills and agents name only tools that exist, and the auditor cannot change a workbook.

use canvas_engine::serde_json::{self, Value};
use canvas_engine::{EngineConfig, Module, ToolSpec};
use sheet_canvas::SheetModule;

const PREFIX: &str = "mcp__plugin_sheet-canvas_engine__";

fn tools() -> Vec<ToolSpec> {
    let config = EngineConfig::from_env("sheet-canvas", "0.0.0", "test", 0);
    SheetModule::new(&config).tools()
}

#[test]
fn the_auditor_only_reads() {
    let agent = std::fs::read_to_string("../../agents/model-auditor.md").unwrap();
    let list = agent.lines().find_map(|line| line.strip_prefix("tools: ")).unwrap();
    let specs = tools();
    let mut ours = 0;
    for tool in list.split(", ") {
        let Some(name) = tool.strip_prefix(PREFIX) else {
            assert!(["Read", "Grep", "Glob"].contains(&tool), "{tool} can change files");
            continue;
        };
        let spec = specs.iter().find(|spec| spec.name == name);
        let spec = spec.unwrap_or_else(|| panic!("there is no tool {name}"));
        // Opening a workbook starts its canvas, and changes nothing in it.
        assert!(spec.read_only || name == "open_workbook", "{name} can change a workbook");
        ours += 1;
    }
    assert!(ours >= 8);
}

#[test]
fn no_two_tools_share_a_name() {
    let mut names: Vec<String> = tools().into_iter().map(|spec| spec.name).collect();
    let all = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), all);
}

#[test]
fn claude_can_be_woken_from_the_canvas_at_any_point_of_a_session() {
    let hooks = std::fs::read_to_string("../../hooks/hooks.json").unwrap();
    let hooks: Value = serde_json::from_str(&hooks).unwrap();
    for event in
        ["SessionStart", "UserPromptSubmit", "PostToolUse", "Stop", "StopFailure", "Notification"]
    {
        let groups = hooks["hooks"][event].as_array().unwrap();
        let all = groups.iter().flat_map(|group| group["hooks"].as_array().unwrap());
        let listen = all
            .filter(|hook| hook["args"][1].as_str().unwrap().starts_with("listen"))
            .collect::<Vec<_>>();
        assert!(listen.len() == 1 && listen[0]["asyncRewake"] == true, "{event}");
    }
}
