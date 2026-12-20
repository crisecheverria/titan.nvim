-- How much work titan.nvim does, in numbers to compare before and after a
-- change. Headless, without titand or a screen.
-- nvim --headless -u NONE -l test/bench.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)

local function ms(from) return (vim.uv.hrtime() - from) / 1e6 end
local function say(what, value) io.stdout:write(("%-62s %9.1f ms\n"):format(what, value)) end

local t = vim.uv.hrtime()
local titan = require("titan")
-- A socket of its own, with nothing there: never the titand you use.
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname() })
say("loading the plugin and setup()", ms(t))
local C = titan._state()
C.request = function() end

-- A long conversation: `turns` of a message, a tool, its result and a reply
-- with a table and a code block.
local function conversation(turns)
  local items = {}
  local function add(item)
    item.id = #items + 1
    items[#items + 1] = item
  end
  for n = 1, turns do
    add({ kind = "user", text = "message " .. n })
    add({ kind = "tool", name = "Bash", description = "run the tests" })
    add({ kind = "tool_result", text = "ok\nok" })
    add({ kind = "assistant", text = "## Part\n\nSome `code` and **bold**.\n\n| a | b |\n|---|---|\n| 1 | 22 |\n\n```lua\nlocal x = 1\n```\n" })
  end
  return items
end

-- A reply of `frames` pieces arriving at the end of a conversation of
-- `turns`: the processor time Neovim's main loop spends on it.
local function stream(turns, frames)
  local key = "bench" .. turns
  titan.open(key)
  local feed = C.feeds[key]
  feed:receive({ type = "reset", items = conversation(turns) })
  vim.wait(1500)
  local from = os.clock()
  for n = 1, frames do
    feed:receive({ type = "stream", text = (n % 40 == 0 and "\n\n- " or "") .. "word" .. n .. " " })
    vim.wait(16, function() return false end, 1)
  end
  return (os.clock() - from) * 1000, feed, key
end
say("a reply of 200 frames after 10 turns, processor time", (stream(10, 200)))
local spent, feed, key = stream(1000, 200)
say("the same after 1000 turns", spent)

-- Under neorex, with a `rex` that takes 40 ms to answer: how long Neovim
-- can't take a key while a reply is written to the session's mddog pane.
local View = require("titan.view")
local rex = vim.fn.tempname()
vim.fn.writefile({ "#!/bin/sh", "sleep 0.04", "echo 100%" }, rex)
vim.uv.fs_chmod(rex, 493)
View.rex = function() return rex end
View.panes[key], View.base[key] = "block", ("a line of the conversation\n"):rep(20000)
local stuck, last, worst = 0, vim.uv.hrtime(), 0
local beat = vim.uv.new_timer()
beat:start(0, 5, vim.schedule_wrap(function()
  local gap = ms(last)
  last = vim.uv.hrtime()
  worst = math.max(worst, gap)
  stuck = stuck + (gap > 25 and gap or 0)
end))
for n = 1, 120 do
  View.live(key, ("reply "):rep(n))
  vim.wait(16, function() return false end, 1)
end
vim.wait(500)
beat:close()
View.panes[key] = nil
say("2 s of a reply in mddog: Neovim stuck, in all", stuck)
say("  the longest one", worst)

-- What titand sends: one line of 12 MB (a long conversation opened), and
-- 30,000 short ones.
local function receive(text)
  local sock = vim.fn.tempname()
  local server = vim.uv.new_pipe(false)
  assert(server:bind(sock))
  server:listen(1, function()
    local client = vim.uv.new_pipe(false)
    server:accept(client)
    client:write(text .. '{"type":"spaces","spaces":[]}\n')
  end)
  titan.config.socket = sock
  if C.pipe then C.pipe:close() end
  C.pipe, C.spaces = nil, nil
  local from = os.clock()
  titan.connect()
  assert(vim.wait(60000, function() return C.spaces ~= nil end, 1), "titand's lines didn't arrive")
  local took = (os.clock() - from) * 1000
  return took
end
say("a 12 MB message from titand, processor time", receive('{"type":"x","text":"' .. ("y"):rep(12e6) .. '"}\n'))
say("30,000 short ones", receive(('{"type":"x","text":"hello"}\n'):rep(30000)))
os.exit(0)
