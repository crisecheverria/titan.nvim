-- :checkhealth titan says what is missing, and only looks: it builds,
-- downloads and starts nothing. Headless, without titand.
-- nvim --headless -u NONE -l test/health.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local tmp = vim.fn.tempname()
vim.fn.mkdir(tmp .. "/bin", "p")
vim.env.XDG_DATA_HOME = tmp .. "/data"
-- Stand-ins that note being run: none of them should be.
for _, name in ipairs({ "curl", "cargo" }) do
  vim.fn.writefile({ "#!/bin/sh", "echo " .. name .. " >> '" .. tmp .. "/ran'", "exit 1" }, tmp .. "/bin/" .. name)
  vim.uv.fs_chmod(tmp .. "/bin/" .. name, 493)
end
vim.env.PATH = tmp .. "/bin:/usr/bin:/bin" -- no claude, titand or terminal-notifier

local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

-- What the check says, level and text, instead of a report.
local said, real = {}, {}
for _, level in ipairs({ "start", "ok", "info", "warn", "error" }) do
  real[level] = vim.health[level]
  vim.health[level] = function(msg) said[#said + 1] = { level, msg } end
end
local function heard(level, words)
  for _, s in ipairs(said) do
    if s[1] == level and s[2]:find(words, 1, true) then return true end
  end
  return false
end
local function run(opts)
  package.loaded["titan.health"] = nil
  require("titan").setup(vim.tbl_extend("force", { notify = false, socket = tmp .. "/none.sock" }, opts))
  said = {}
  require("titan.health").check()
end

run({ cmd = { tmp .. "/nowhere/titand" }, colour = "red" })
check(heard("start", "titand") and heard("start", "Claude Code") and heard("start", "setup()"), "it has its sections")
check(heard("error", "claude isn't on the PATH"), "a missing claude is an error")
check(heard("warn", "colour"), "an option it doesn't know is named: " .. vim.inspect(said[#said]))
check(not heard("warn", "notify"), "and the known ones aren't")
check(heard("info", "Nothing answers at"), "nothing on the socket is only a note while titan.nvim can start titand")
if vim.fn.has("mac") == 1 then
  check(heard("warn", "terminal-notifier"), "a missing terminal-notifier is a warning")
end

-- titand there, its helpers not.
vim.fn.writefile({ "#!/bin/sh" }, tmp .. "/bin/titand")
vim.uv.fs_chmod(tmp .. "/bin/titand", 493)
run({ cmd = { "titand" }, colour = nil })
check(heard("ok", "titand: " .. tmp .. "/bin/titand"), "titand on the PATH is found")
check(heard("warn", "titan-mcp isn't beside titand") and heard("warn", "titan-agentd isn't beside titand"), "missing helpers are warnings")

run({ cmd = false })
check(heard("warn", "cmd = false"), "with cmd = false, nothing on the socket is a warning")

-- A socket that answers.
local server = vim.fn.serverstart(("/tmp/titan-health-%d.sock"):format(vim.fn.getpid())) -- short: macOS caps socket paths
run({ cmd = false, socket = server })
check(heard("ok", "titand answers at"), "a socket that answers is found")
vim.fn.serverstop(server)

check(vim.uv.fs_stat(tmp .. "/ran") == nil, "it ran nothing (no curl, no cargo)")
check(vim.uv.fs_stat(tmp .. "/data/titan/tools") == nil, "and downloaded nothing")

-- The real report: no Lua error in it.
for level, f in pairs(real) do vim.health[level] = f end
vim.cmd("checkhealth titan")
local report = ""
vim.wait(3000, function()
  for _, b in ipairs(vim.api.nvim_list_bufs()) do
    if vim.bo[b].filetype == "checkhealth" then
      report = table.concat(vim.api.nvim_buf_get_lines(b, 0, -1, false), "\n")
    end
  end
  return report:find("setup()", 1, true) ~= nil
end)
check(report:find("titand", 1, true) ~= nil and not report:find("ERROR Failed to run healthcheck", 1, true), ":checkhealth titan runs")

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
