#!/bin/sh
# Runs titand on a fake Claude in a folder of its own and checks titan.nvim
# against it, headless. `run.sh flood` floods a turn to measure the feed.
set -e
here=$(cd "$(dirname "$0")" && pwd); repo=$(cd "$here/.." && pwd)
# How the modules are layered and that breaking it is caught, the public
# functions, options and keys, other agents, Spaces on screen (the strip, their tab pages),
# what a deleted Space leaves,
# what a reply arriving costs, what is downloaded, the reader in each terminal,
# which request the inbox's keys answer, titand outliving the Neovim that
# started it, Titan's own Markdown style, what :Titan end asks, where the rest is
# asked, what neorex's own vim.ui doesn't take, and :checkhealth titan,
# each on its own.
if [ "$1" != flood ]; then
  nvim --headless -u NONE -l "$here/architecture.lua"
  nvim --headless -u NONE -l "$here/architecture_breaks.lua"
  nvim --headless -u NONE -l "$here/api.lua"
  nvim --headless -u NONE -l "$here/agents.lua"
  nvim --headless -u NONE -l "$here/side.lua"
  nvim --headless -u NONE -l "$here/spaces.lua"
  nvim --headless -u NONE -l "$here/tidy.lua"
  nvim --headless -u NONE -l "$here/notes.lua"
  nvim --headless -u NONE -l "$here/inbox.lua"
  nvim --headless -u NONE -l "$here/start.lua"
  nvim --headless -u NONE -l "$here/progress.lua"
  nvim --headless -u NONE -l "$here/rex_status.lua"
  nvim --headless -u NONE -l "$here/work.lua"
  nvim --headless -u NONE -l "$here/tools.lua"
  nvim --headless -u NONE -l "$here/reader.lua"
  nvim --headless -u NONE -l "$here/markdown.lua"
  nvim --headless -u NONE -l "$here/end.lua"
  nvim --headless -u NONE -l "$here/palette.lua"
  nvim --headless -u NONE -l "$here/neorex.lua"
  nvim --headless -u NONE -l "$here/health.lua"
fi
w=$(mktemp -d /tmp/titan-nvim.XXXX); w=$(cd "$w" && pwd -P)
mkdir -p "$w/claude" "$w/project" "$w/support" "$w/mcp"
printf '{"projects":{"%s":{"hasTrustDialogAccepted":true}}}' "$w/project" > "$w/claude/.claude.json"
# A project with a file to mention and edit.
mkdir -p "$w/project/config"; printf 'version: 1\nsessions: opt-in\n' > "$w/project/config/settings.yaml"
(cd "$w/project" && git init -q && git add . && git -c user.name=t -c user.email=t@t commit -q -m start)
mkdir -p "$w/config/titan"
# Titan's config is the check's own, not this Mac's.
export XDG_CACHE_HOME="$w/cache" XDG_DATA_HOME="$w/data" XDG_CONFIG_HOME="$w/config" TITAN_GPUI_SUPPORT_DIR="$w/support" CLAUDE_CONFIG_DIR="$w/claude" TITAN_GPUI_SCRIPT=1 TITAND_SOCKET="$w/t.sock"
if [ "$1" = flood ]; then claude="$here/fake_flood.py"; else claude="$repo/crates/titan-core/tests/fake_claude.py"; fi
# Run from inside an agent, the fake would pass for an outside one, which
# Titan's tools refuse.
#
# titand is started by a script of its own, which :Titan restart runs too;
# it leaves titand's pid for the end.
cat > "$w/titand.sh" <<START
#!/bin/sh
echo \$\$ > "$w/titand.pid"
exec env -u CLAUDECODE -u AI_AGENT TITAND_REX="$repo/crates/titand/tests/fake/rex.py" FAKE_REX_LOG="$w/rex.log" \\
  "$repo/target/debug/titand" --no-import --no-daemon --no-notify --claude "$claude" --env FAKE_LOG="$w/log" --env FAKE_DELAY=100 --env FAKE_MCP_DIR="$w/mcp" 2>>"$w/titand.log"
START
chmod +x "$w/titand.sh"
"$w/titand.sh" &
trap 'kill $(cat "$w/titand.pid") 2>/dev/null; sleep 0.3; rm -rf "$w" "$w.worktrees"' EXIT
sleep 0.5
# The reader opens and closes panes: none of this terminal's.
env -u REX_BLOCK -u TMUX -u KITTY_WINDOW_ID -u WEZTERM_PANE -u ITERM_SESSION_ID TERM_PROGRAM= nvim --headless -u NONE -l "$here/check.lua" "$here/.." "$w/project" "$1" "$w/titand.sh"
