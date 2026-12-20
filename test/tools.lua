-- mddog's reader and neorex are downloaded by :Titan tools alone, never as
-- Neovim starts, and used once they're there. Headless, with a stand-in for
-- curl: nothing is fetched.
-- nvim --headless -u NONE -l test/tools.lua [startup|keeps]   (both without)
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local tmp = vim.fn.tempname()
vim.fn.mkdir(tmp .. "/bin", "p")
vim.env.XDG_DATA_HOME = tmp .. "/data" -- none installed there
vim.fn.writefile({ "#!/bin/sh", "echo \"$@\" >> '" .. tmp .. "/fetched'", "exit 22" }, tmp .. "/bin/curl")
vim.uv.fs_chmod(tmp .. "/bin/curl", 493)
vim.env.PATH = tmp .. "/bin:" .. vim.env.PATH

local titan = require("titan")
local said = {}
vim.notify = function(msg) said[#said + 1] = msg end
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end
local function fetched()
  local file = tmp .. "/fetched"
  local lines = vim.uv.fs_stat(file) and vim.fn.readfile(file) or {}
  vim.fn.delete(file)
  return lines
end
local function setup(opts)
  titan.setup(vim.tbl_extend("force", { cmd = false, notify = false, socket = tmp .. "/none" }, opts))
  vim.api.nvim_exec_autocmds("VimEnter", {})
  vim.wait(700)
end

local function startup()
  setup({})
  local got = fetched()
  check(#got == 0 and #said == 0, "setup() downloads nothing and says nothing: " .. vim.inspect(got) .. vim.inspect(said))
  check(vim.uv.fs_stat(vim.fn.stdpath("data") .. "/titan/tools") == nil, "and leaves no folder for it")
end

-- What was so already, and stays.
local function keeps()
  setup({ tools = false })
  fetched()
  vim.cmd("Titan tools")
  vim.wait(500)
  check(#fetched() == 0 and (said[#said] or ""):find("downloads nothing", 1, true) ~= nil, "with tools = false, :Titan tools downloads nothing either: " .. tostring(said[#said]))
  titan.config.tools = true
  vim.cmd("Titan tools")
  vim.wait(5000, function() return (said[#said] or ""):find("couldn't download", 1, true) ~= nil end)
  local got = table.concat(fetched(), "\n")
  check(got:find("/mddog/releases/", 1, true) ~= nil and got:find("/neorex/releases/", 1, true) ~= nil, "else it downloads mddog's reader and neorex: " .. got)
  check((said[#said] or ""):find("couldn't download", 1, true) ~= nil, "and says when it can't: " .. tostring(said[#said]))

  -- One installed, at an older pin: used as it is.
  local Tools, Reader = require("titan.tools"), require("titan.reader")
  vim.fn.mkdir(Tools.bin, "p")
  vim.fn.writefile({ "#!/bin/sh" }, Tools.bin .. "/mdd")
  vim.uv.fs_chmod(Tools.bin .. "/mdd", 493)
  check(not Tools.current("mdd") and Reader.exe() == Tools.bin .. "/mdd", "one installed before the pins moved is still the reader's: " .. tostring(Reader.exe()))
end

local only = arg[1]
for _, part in ipairs({ { "startup", startup }, { "keeps", keeps } }) do
  if not only or only == part[1] then part[2]() end
end
vim.fn.delete(tmp, "rf")
if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
os.exit(0)
