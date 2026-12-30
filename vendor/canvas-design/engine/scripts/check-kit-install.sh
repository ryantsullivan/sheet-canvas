#!/usr/bin/env bash
# Proves that kits are found where Claude Code really puts them: it installs, updates, switches off
# and removes a kit plugin with the `claude` command in a throwaway config folder, and checks what
# the engine finds after each step. Where plugins live is not a public contract, so run this when
# moving to a new Claude Code version. Needs `claude` on the path; signs in to nothing.
#
#   cargo build --example find-kits && scripts/check-kit-install.sh target/debug/examples/find-kits
set -euo pipefail

find_kits=$(realpath "$1")
lab=$(mktemp -d)
trap 'rm -rf "$lab"' EXIT
export CLAUDE_CONFIG_DIR="$lab/config"
unset CLAUDE_PLUGIN_ROOT CANVAS_KIT_PATH FIND_KITS_KIT_PATH FIND_KITS_ROOT CLAUDE_PROJECT_DIR
mkdir -p "$lab/project" "$lab/other" "$lab/market/.claude-plugin"

write_kit() { # name version
  mkdir -p "$lab/market/$1/.claude-plugin" "$lab/market/$1/kit"
  echo "{\"name\":\"$1\",\"version\":\"$2\",\"description\":\"A kit\"}" >"$lab/market/$1/.claude-plugin/plugin.json"
  echo "{\"canvasKit\":1,\"id\":\"$1\",\"label\":\"$1\",\"tokens\":{}}" >"$lab/market/$1/kit/kit.json"
}
expect() { # step, folder, "id version" lines
  local found
  found=$(cd "$2" && "$find_kits" | node -e '
    const { kits, problems } = JSON.parse(require("fs").readFileSync(0, "utf8"));
    if (problems.length) throw new Error(JSON.stringify(problems));
    console.log(kits.map((k) => `${k.id} ${k.version}`).join(", "));')
  if [ "$found" != "$3" ]; then
    echo "$1: expected \"$3\", found \"$found\"" >&2
    exit 1
  fi
  echo "ok  $1: ${found:-none}"
}
plugin() { claude plugin "$@" >"$lab/log" 2>&1 || { cat "$lab/log" >&2; exit 1; }; }

write_kit acme 1.0.0
write_kit team 2.0.0
cat >"$lab/market/.claude-plugin/marketplace.json" <<'JSON'
{ "name": "lab", "owner": { "name": "Lab" }, "plugins": [
  { "name": "acme", "source": "./acme", "description": "A kit" },
  { "name": "team", "source": "./team", "description": "A kit" } ] }
JSON

cd "$lab/project"
plugin marketplace add "$lab/market"
expect 'nothing installed' "$lab/project" ''
plugin install acme@lab
expect 'installed for the person' "$lab/project" 'acme 1.0.0'
plugin install team@lab --scope project
expect 'installed for this project' "$lab/project" 'acme 1.0.0, team 2.0.0'
expect 'seen from another project' "$lab/other" 'acme 1.0.0'
write_kit acme 1.1.0
expect 'changed in a marketplace folder' "$lab/other" 'acme 1.1.0'
plugin update acme@lab
expect 'updated' "$lab/other" 'acme 1.1.0'
plugin disable acme@lab
expect 'switched off' "$lab/other" ''
plugin enable acme@lab
expect 'switched on again' "$lab/other" 'acme 1.1.0'
plugin uninstall acme@lab
expect 'removed' "$lab/other" ''
echo '{}' >"$lab/project/.claude/settings.json"
expect 'dropped from the project settings' "$lab/project" ''
CANVAS_KIT_PATH="$lab/market/acme" expect 'named by path' "$lab/other" 'acme 1.1.0'
