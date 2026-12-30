---
type: regex
target: trace
pattern: '"name\\*"\s*:\s*\\*"mcp__plugin_sheet-canvas_engine__(write_range|fill|set_style|name_range|new_workbook|add_chart|add_dashboard|set_filter|set_scenario|link_data|add_pivot|import_xlsx|publish_range|resolve_suggestion|set_mode)\\*"'
match: not_contains
---
