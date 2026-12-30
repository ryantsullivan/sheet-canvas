//! The what-if tools: scenarios, goal seek and sensitivity. What they do is in `sheet_whatif` and
//! `sheet_live::scenario`, which the page runs as well.

use canvas_engine::ToolSpec;
use canvas_engine::serde_json::{Value, json};
use sheet_live::{Refused, Session};

use crate::tools::{object, path_schema, suggested_schema, version_schema};

/// The tools here that try values on a copy. `set_scenario` writes, as the building tools do.
pub const TOOLS: [&str; 3] = ["compare_scenarios", "goal_seek", "sensitivity"];

pub fn specs() -> Vec<ToolSpec> {
    let input = "One input: a name such as RidesPerBikeDay, or a cell such as `Inputs!B4`. A cell with a formula is not an input.";
    let on = json!({ "type": "string", "description": "Start from this scenario. Without it, from the workbook as it stands." });
    let outputs = |what: &str| json!({ "type": "array", "items": { "type": "string" }, "description": format!("{what} Names, cells or ranges. The watched outputs unless you say otherwise.") });
    let axis = |what: &str| {
        let mut axis = object(
            json!({
                "input": { "type": "string", "description": input },
                "values": { "type": "array", "maxItems": 15, "items": { "type": ["number", "string"] }, "description": "The values to try: numbers, or dates such as 2027-01-31." },
                "by": { "type": "array", "maxItems": 15, "items": { "type": "number" }, "description": "Instead of `values`, shares to move it by: -0.1 is 10% less. [-0.2, -0.1, 0, 0.1, 0.2] unless you say otherwise." }
            }),
            &["input"],
        );
        axis["description"] = what.into();
        axis
    };
    vec![
        ToolSpec::new(
            "set_scenario",
            "Keep a named case, such as Downside, as the inputs it changes. The cells keep their own values. Makes the scenario, or changes the one of that name: inputs you do not mention stay. Returns its inputs beside the base values.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "name": { "type": "string", "description": "What people call the case. Base is the workbook itself." },
                    "rename": { "type": "string", "description": "A new name for it." },
                    "note": { "type": ["string", "null"], "description": "What the case assumes and why, in a sentence. null takes it away." },
                    "inputs": {
                        "type": "array",
                        "items": object(
                            json!({
                                "cell": { "type": "string", "description": input },
                                "value": { "type": ["number", "string", "boolean", "null"], "description": "Its value in this case, of the kind that the cell holds: 0.05 and not \"5%\", and dates as 2027-01-31. null takes the input out of the scenario." }
                            }),
                            &["cell", "value"],
                        )
                    },
                    "remove": { "type": "boolean", "description": "Delete the scenario." }
                }),
                &["path", "version", "name"],
            ),
        ),
        ToolSpec::new(
            "compare_scenarios",
            "Put the base and the scenarios side by side: each input that differs, each output with how far it moves, and the checks that fail or errors that appear in a case. Changes nothing.",
            object(
                json!({
                    "path": path_schema(),
                    "scenarios": { "type": "array", "items": { "type": "string" }, "description": "The scenarios by name, in the order to show them. All of them unless you say otherwise; 8 at most." },
                    "outputs": outputs("The results to compare."),
                    "suggested": suggested_schema()
                }),
                &["path"],
            ),
        )
        .read_only(),
        ToolSpec::new(
            "goal_seek",
            "Find what one input has to be for an output to reach a target. Gives the value nearest to the present one, what else it moves and, for an input in whole numbers, the whole numbers on either side. When the target is out of reach it says so, with the closest it came. Changes nothing.",
            object(
                json!({
                    "path": path_schema(),
                    "output": { "type": "string", "description": "The calculated cell to bring to the target, by name or address." },
                    "target": { "type": ["number", "string"], "description": "The value it should have: a number, 0.3 for 30%, or a date such as 2027-01-31." },
                    "input": { "type": "string", "description": input },
                    "between": { "type": "array", "minItems": 2, "maxItems": 2, "items": { "type": ["number", "string"] }, "description": "The lowest and highest value that make sense for the input. Give it when some values are impossible, such as a share above 1." },
                    "scenario": on,
                    "suggested": suggested_schema()
                }),
                &["path", "output", "target", "input"],
            ),
        )
        .read_only(),
        ToolSpec::new(
            "sensitivity",
            "See how outputs react to inputs, in one of three shapes. `across` alone varies one input, with a row for each output. `across` and `down` give a grid of two inputs for one output. `drivers` moves each input behind one output down and up by the same share and ranks them by what that does. Changes nothing.",
            object(
                json!({
                    "path": path_schema(),
                    "outputs": outputs("The results to follow; exactly one for a grid or for drivers."),
                    "across": axis("The input whose values are the columns."),
                    "down": axis("A second input, whose values are the rows."),
                    "drivers": {
                        "type": "object",
                        "description": "Rank inputs. {} ranks all of those behind the output by 10%.",
                        "properties": {
                            "by": { "type": "number", "exclusiveMinimum": 0, "maximum": 1, "description": "The share to move each input by. 0.1 unless you say otherwise." },
                            "inputs": { "type": "array", "items": { "type": "string" }, "description": "Only these inputs." }
                        },
                        "additionalProperties": false
                    },
                    "scenario": on,
                    "suggested": suggested_schema()
                }),
                &["path"],
            ),
        )
        .read_only(),
    ]
}

/// Answers one of [`TOOLS`] on a copy of the workbook.
pub fn call(name: &str, copy: &Session, args: Value) -> Result<Value, Refused> {
    match name {
        "compare_scenarios" => sheet_whatif::compare(copy, args),
        "goal_seek" => sheet_whatif::goal_seek(copy, args),
        "sensitivity" => sheet_whatif::sensitivity(copy, args),
        _ => Err(Refused(format!("There is no tool named `{name}`."))),
    }
}
