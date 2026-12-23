-- Neovide's progress bar: it fills while the session in view works, and
-- runs out when the turn ends, the session waits on you, or another
-- session comes into view. Headless, without titand or Neovide: feeds are
-- made by hand, and the Progress events Neovide would hear are kept here.
-- nvim --headless -u NONE -l test/progress.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
-- Neovim before 0.12 has no Progress event, and the plugin sends none it
-- could hear: nothing to check.
if vim.fn.exists("##Progress") == 0 then
  print("skip this Neovim has no Progress event: the progress bar not checked")
  os.exit(0)
end
local titan = require("titan")
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

local heard = {}
vim.api.nvim_create_autocmd("Progress", {
  callback = function(ev)
    heard[#heard + 1] = ev.data
  end,
})
local function last() return heard[#heard] end

-- A feed as far as the bar cares: its buffers, its key, whether it is busy.
local function feed(key)
  local f = { key = key, buf = vim.api.nvim_create_buf(true, true), prompt = vim.api.nvim_create_buf(true, true) }
  f.working = false
  function f:busy() return self.working end
  C.feeds[key] = f
  return f
end
C.sessions = { { key = "a1", title = "Fix the bar" }, { key = "a2", title = "Other one" } }
local a1, a2 = feed("a1"), feed("a2")
local Progress = require("titan.progress")

vim.api.nvim_set_current_buf(a1.buf)
a1.working = true
Progress.refresh()
check(#heard == 0, "not in Neovide: no bar")

vim.g.neovide = true
Progress.refresh()
check(last() and last().status == "running" and last().percent < 100, "in Neovide: the bar starts while the session in view works")
check(last().title == "Fix the bar" and last().source == "titan", "named after the session")
local n = #heard
Progress.refresh()
check(#heard == n, "asked again with nothing changed: nothing sent")

a1.working = false
Progress.refresh()
check(last().percent == 100 and last().status == "success", "the turn ends: the bar runs out")

a1.working = true
Progress.refresh()
check(last().status == "running", "a new turn: the bar again")
vim.api.nvim_set_current_buf(a2.buf)
check(last().percent == 100, "another session (not working) in view: the bar runs out")
vim.api.nvim_set_current_buf(a1.prompt)
check(last().status == "running", "back in the working session's prompt: the bar again")

vim.cmd("enew")
check(last().status == "running", "a file in the same tab, the session still shown: the bar stays")
vim.cmd("tabnew")
check(last().percent == 100, "a tab page without the session: the bar runs out")
vim.cmd("tabclose")
check(last().status == "running", "back in its tab page: the bar again")

titan.setup({ progress = false })
check(last().percent == 100, "progress = false: the bar runs out")
n = #heard
Progress.refresh()
check(#heard == n, "and stays away")
titan.setup({ progress = true })
a1.working = false
Progress.refresh()

for _, m in ipairs(vim.api.nvim_list_bufs()) do
  if vim.fn.getbufinfo(m)[1].name:find("^titan") then
    pcall(vim.api.nvim_buf_delete, m, { force = true })
  end
end
print(failed == 0 and "progress: all ok" or ("progress: " .. failed .. " failed"))
vim.cmd(failed == 0 and "qa!" or "cq!")
