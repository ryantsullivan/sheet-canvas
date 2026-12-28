#!/bin/sh
# Starts the engine of a canvas plugin on this system. It ships as `scripts/<name>-engine`, beside
# `<name>-engine-linux` and `<name>-engine.exe`. Windows starts the .exe instead of this file, and needs
# no shell. Where no engine can run, the start of a session says so once and the other hooks stay quiet,
# so a broken install never blocks work. See docs/PLUGIN.md.
name=$(basename "$0" -engine)
dir=$(dirname "$0")
engine=""
why=""
case "$(uname -s) $(uname -m)" in
  "Linux x86_64" | "Linux amd64") engine="$dir/$name-engine-linux" ;;
  MINGW* | MSYS* | CYGWIN*) engine="$dir/$name-engine.exe" ;;
  *) why="the engine cannot run on this machine, which needs to be 64-bit x86 with Linux or Windows" ;;
esac
if [ -n "$engine" ]; then
  # A hook runs with each prompt and edit, so one that cannot start may not fail there.
  if [ ! -x "$engine" ]; then
    why="the engine binary is missing"
  elif [ "$1" != "hook" ] || "$engine" --version >/dev/null 2>&1; then
    exec "$engine" "$@"
  else
    why="the engine is there but cannot run on this machine"
  fi
fi
text="$name cannot start: $why. Its tools and the canvas are not available until that is fixed."
if [ "$1" != "hook" ]; then
  echo "$text" >&2
  exit 1
fi
[ "$2" = "session-start" ] || exit 0
printf '{"systemMessage":"%s","hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"%s"}}\n' "$text" "$text"
