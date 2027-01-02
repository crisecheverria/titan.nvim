-- Sessions with another agent than Claude: how they start, whose name shows,
-- and their own models. Headless, without titand.
-- nvim --headless -u NONE -l test/agents.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local titan = require("titan")
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
local asked, said, listed
C.request = function(_, msg) asked = msg end
vim.notify = function(msg) said = msg end
vim.ui.select = function(items, opts, done)
  listed = vim.tbl_map(opts.format_item or tostring, items)
  done(items[#items])
end

local dir = vim.fn.fnamemodify(vim.fn.tempname(), ":h")
for _, agent in ipairs({ "antigravity", "mistral" }) do
  vim.cmd("Titan " .. agent .. " " .. dir)
  check(asked.op == "new" and asked.agent == agent and asked.cwd == dir, ":Titan " .. agent .. " starts one: " .. vim.inspect(asked))
end
vim.cmd("Titan new " .. dir)
check(asked.op == "new" and asked.agent == nil, ":Titan new is still Claude's")
vim.cmd("Titan commands")
check(table.concat(listed, "\n"):find("mistral", 1, true) ~= nil, ":Titan commands lists it")

C.sessions = { { key = "m1", title = "Mistral", agent = "Mistral", cwd = dir, state = "idle" } }
titan.open("m1")
vim.cmd("stopinsert")
local feed = C.feeds.m1
local function bar()
  feed:winbar()
  return vim.wo[vim.fn.win_findbuf(feed.prompt)[1]].winbar
end
feed.status = { agent = "Mistral", state = "blocked", needs_you = true }
check(bar():find("Mistral waits on you", 1, true) ~= nil, "the prompt's bar names it: " .. bar())
feed.status = { state = "blocked", needs_you = true }
check(bar():find("Claude waits on you", 1, true) ~= nil, "and Claude for a titand that doesn't say")

feed.status = { agent = "Mistral", state = "idle", models = {} }
asked, listed = nil, nil
vim.cmd("Titan model")
check(listed == nil and asked == nil and said:find("send it a message first", 1, true) ~= nil, "no models known before it starts: " .. tostring(said))
feed.status.models = { { id = "small-1", name = "Small" }, { id = "medium-3", name = "Medium 3" } }
vim.cmd("Titan model")
check(vim.deep_equal(listed, { "Small", "Medium 3" }), "then its own, by name: " .. vim.inspect(listed))
check(asked and asked.op == "model" and asked.model == "medium-3", "and the one picked is set by its id: " .. vim.inspect(asked))

print(failed == 0 and "all passed" or failed .. " failed")
os.exit(failed == 0 and 0 or 1)
