-- The reader (R) in each terminal: what it runs to open its pane, find it
-- again and close it. Headless, with stand-ins for the terminals' commands.
-- nvim --headless -u NONE -l test/reader.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local tmp = vim.fn.tempname()
vim.fn.mkdir(tmp .. "/bin", "p")
vim.env.XDG_CACHE_HOME, vim.env.XDG_DATA_HOME = tmp .. "/cache", tmp .. "/data"
-- Each writes down how it was called, a word a line, and says $tmp/says.
for _, name in ipairs({ "tmux", "kitten", "wezterm", "rex", "osascript", "ps", "mdd" }) do
  vim.fn.writefile({ "#!/bin/sh", "for a in " .. name .. ' "$@"; do printf "%s\\037" "$a" >> \'' .. tmp .. "/ran'; done",
    "echo >> '" .. tmp .. "/ran'", "case $1$2 in blockls) cat '" .. tmp .. "/blocks' ;; *) cat '" .. tmp .. "/says' ;; esac" }, tmp .. "/bin/" .. name)
  vim.uv.fs_chmod(tmp .. "/bin/" .. name, 493)
end
vim.env.PATH, vim.env.EDITOR = tmp .. "/bin:" .. vim.env.PATH, "ed"
local Reader = require("titan.reader")
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end
local function says(text, blocks)
  vim.fn.writefile({ text }, tmp .. "/says")
  vim.fn.writefile({ blocks or '{"blocks":[]}' }, tmp .. "/blocks")
end
-- What ran since the last time, the file's and mdd's paths said short.
local function ran()
  if not vim.uv.fs_stat(tmp .. "/ran") then return "" end
  local text = table.concat(vim.fn.readfile(tmp .. "/ran"), "\n"):gsub("\31", " ")
  vim.fn.delete(tmp .. "/ran")
  return (text:gsub(vim.pesc(tmp .. "/bin/mdd"), "MDD"):gsub(vim.pesc(Reader.file()), "FILE"):gsub(" *\n", "\n"):gsub("%s+$", ""))
end
local ENV = { "TMUX", "REX_BLOCK", "KITTY_WINDOW_ID", "WEZTERM_PANE", "ITERM_SESSION_ID", "TERM_PROGRAM" }
local RUN = "/usr/bin/env EDITOR=ed MDD FILE"

-- In the terminal `env` sets: R opens with `open`; again, only `find` runs;
-- leaving runs `close`.
local function terminal(name, env, id, want)
  for _, k in ipairs(ENV) do vim.env[k] = env[k] end
  vim.fn.delete(vim.fs.dirname(Reader.file()) .. "/pane.json")
  says(id)
  Reader.show("# One")
  local got = ran()
  if want.open then
    check(got == want.open, name .. " opens it beside Neovim: " .. got)
  else
    check(got:find(want.opens, 1, true) ~= nil and got:find("EDITOR=ed", 1, true) ~= nil, name .. " opens it beside Neovim")
  end
  if want.there then says(want.there, want.blocks) end
  Reader.show("# Two")
  got = ran()
  check(want.finds and got:find(want.finds, 1, true) ~= nil and not got:find(want.opens, 1, true) or got == want.find, name .. ", shown again: " .. got:sub(-60))
  check(vim.fn.readfile(Reader.file())[1] == "# Two", "its file has the new text")
  Reader.close()
  got = ran()
  check(want.closes and got:find(want.closes, 1, true) ~= nil or got == want.close, name .. ", closed as Neovim quits: " .. got:sub(-60))
end

terminal("tmux", { TMUX = "x" }, "%7", {
  open = "tmux split-window -h -d -P -F #{pane_id} " .. RUN,
  find = "tmux display-message -p -t %7 #{pane_id}",
  close = "tmux kill-pane -t %7",
})
terminal("kitty", { KITTY_WINDOW_ID = "1" }, "7", {
  open = "kitten @ launch --location=vsplit --keep-focus " .. RUN,
  find = "kitten @ ls --match id:7",
  close = "kitten @ close-window --match id:7",
})
terminal("WezTerm", { WEZTERM_PANE = "3" }, "7", {
  open = "wezterm cli split-pane --right -- " .. RUN .. "\nwezterm cli activate-pane --pane-id 3",
  find = "wezterm cli split-pane --right -- " .. RUN .. "\nwezterm cli activate-pane --pane-id 3",
  close = "",
})
local LS = "rex block ls --json --short=false"
terminal("Rex", { REX_BLOCK = "me" }, '{"block_ids":["b7"]}', {
  open = LS .. "\nrex split --json --focus=false --split right --label Titan reader -b me -- " .. RUN,
  there = "", blocks = '{"blocks":[{"block_id":"me","window_id":"w1"},{"block_id":"b1","window_id":"w2","label":"Titan reader"},{"block_id":"b7","window_id":"w1","label":"Titan reader"}]}',
  find = LS,
  close = LS .. "\nrex block close b7",
})
terminal("iTerm2", { ITERM_SESSION_ID = "w0t0p0:ABC" }, "S7", {
  opens = "split vertically", there = "true",
  finds = "return find(item 1 of argv) is not missing value",
  closes = 'then tell application "iTerm2" to close s',
})
terminal("Ghostty", { TERM_PROGRAM = "ghostty" }, "ttys001 1", {
  opens = "split here direction right", there = "true",
  finds = 'tell application "Ghostty" to return exists',
  closes = 'tell application "Ghostty" to close',
})

-- A pane saved in one terminal isn't the reader in another.
for _, k in ipairs(ENV) do vim.env[k] = nil end
vim.env.TMUX = "x"
says("7")
Reader.show("# Three")
ran()
vim.env.TMUX, vim.env.KITTY_WINDOW_ID = nil, "1"
Reader.show("# Four")
local got = ran()
check(got:find("^kitten @ launch") ~= nil, "one saved in tmux isn't kitty's, which opens its own: " .. got)
Reader.following = false
for _, k in ipairs(ENV) do vim.env[k] = nil end
vim.fn.delete(tmp, "rf")
if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
os.exit(0)
