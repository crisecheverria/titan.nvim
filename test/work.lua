-- What a reply arriving costs: only what changed is done again, and Neovim
-- never waits for Rex meanwhile. Counted, not timed (bench.lua times it).
-- Headless, without titand.
-- nvim --headless -u NONE -l test/work.lua [layout|mddog|stats|open|frame|keeps]   (all without)
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local titan = require("titan")
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
C.request = function() end
local Markdown, View = require("titan.markdown"), require("titan.view")
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

local RICH = "## Part\n\n| a | b |\n|---|---|\n| 1 | 22 |\n\n> [!NOTE]\n> Look.\n\n```lua\nlocal x = 1\n```"
local function turn(n)
  return {
    { id = n .. "u", kind = "user", text = "message " .. n },
    { id = n .. "t", kind = "tool", name = "Bash", description = "run the tests" },
    { id = n .. "r", kind = "tool_result", text = "ok\nok" },
    { id = n .. "a", kind = "assistant", text = RICH },
  }
end

-- A feed in view; `put` gives it lines from titand and waits for them, and
-- for the tables laid out a moment after.
local function feed_of(key)
  titan.open(key)
  vim.cmd("stopinsert")
  local feed = C.feeds[key]
  local function put(...)
    for _, m in ipairs({ ... }) do feed:receive(m) end
    assert(vim.wait(5000, function() return #feed.queue == 0 end, 1))
    vim.wait(80)
  end
  return feed, put
end

local layout_ns = vim.api.nvim_create_namespace("titan_markdown_layout")
local function marks(buf, to)
  return vim.api.nvim_buf_get_extmarks(buf, layout_ns, 0, to or -1, { details = true })
end
-- The marks without their ids, in an order of their own.
local function looks(buf)
  local out = vim.tbl_map(function(m)
    return ("%05d %03d %s"):format(m[2], m[3], vim.inspect(m[4], { newline = "", indent = "" }))
  end, marks(buf))
  table.sort(out)
  return out
end

local function layout()
  local feed, put = feed_of("layout")
  local items = {}
  for n = 1, 20 do vim.list_extend(items, turn(n)) end
  put({ type = "reset", items = items })
  local above = feed:tail_row()
  local before = marks(feed.buf, { above - 1, -1 })
  for n = 1, 5 do put({ type = "stream", text = "\n| c | d |\n|---|---|\n| " .. n .. " | 2 |\n" }) end
  local after = marks(feed.buf, { above - 1, -1 })
  local kept = 0
  for i, m in ipairs(before) do
    if after[i] and after[i][1] == m[1] then kept = kept + 1 end
  end
  check(#before > 100 and kept == #before,
    ("a reply arriving leaves the tables and callouts above it as they were: %d of %d"):format(kept, #before))
  check(#marks(feed.buf) > #after, "while its own are drawn")
end

local function mddog()
  local waited, told, calls = 0, {}, {}
  View.rex = function() return "rex" end
  View.every = 20
  -- Rex answers when `told` says so, as a command running beside Neovim does.
  View.run = function(argv, done)
    calls[#calls + 1] = table.concat(argv, " ", 2)
    if not done then
      waited = waited + 1
      return "100%"
    end
    told[#told + 1] = function(out) done(out) end
  end
  View.panes.s1, View.base.s1 = "block:1", "the conversation"
  local function file() return table.concat(vim.fn.readfile(View.file("s1")), "\n") end
  local function answer(out)
    local all = told
    told = {}
    for _, f in ipairs(all) do f(out) end
  end
  for n = 1, 5 do
    View.live("s1", "reply " .. n)
    vim.wait(40)
  end
  check(waited == 0, "while a reply is written to mddog, Neovim waits for Rex 0 times: " .. waited)
  check(#told == 1, "and asks it once at a time: " .. #told)
  answer("12%")
  check(file() == "the conversation\n\n## Claude\n\nreply 5", "once Rex answers, the newest is written: " .. file())
  vim.wait(400)
  check(not table.concat(calls, "\n"):find("send", 1, true), "scrolled up, mddog is left where it was")
  View.live("s1", "reply 6")
  vim.wait(40)
  answer("100%")
  vim.wait(400)
  check(file():find("reply 6$") ~= nil and calls[#calls] == "send -b block:1 G", "at the end, it shows the new end: " .. calls[#calls])
  View.live("s1", "reply 7")
  vim.wait(40)
  View.question("s1", "## Claude asks")
  answer("100%")
  check(file():find("reply 7\n\n## Claude asks", 1, true) ~= nil, "a question isn't lost to a reply written after: " .. file())
  View.panes = {}
end

local function stats()
  local feed, put = feed_of("stats")
  put({ type = "stream", text = "x", t = 0 })
  local worst = titan.stats(feed).lag_max
  for _ = 1, 1500 do
    feed.queue = { { type = "stream", text = "", t = os.time() * 1000 } }
    feed:flush()
  end
  local function numbers(t)
    local n = 0
    for _, v in pairs(t) do
      n = n + (type(v) == "table" and numbers(v) or type(v) == "number" and 1 or 0)
    end
    return n
  end
  check(numbers(feed.stats) <= 2010, "the numbers kept for :Titan stats don't grow with the session: " .. numbers(feed.stats))
  local st = titan.stats(feed)
  check(st.messages == 1501 and st.lag_max == worst and st.lag_p95 < worst and st.apply_max > 0,
    "it still counts every message and has the slowest draw ever: " .. vim.inspect(st))
end

-- Opening a tool's result leaves the block after it in its place.
local function open()
  local feed, put = feed_of("open")
  put({ type = "reset", items = turn(1) })
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(feed.buf)[1])
  local function line(id) return vim.api.nvim_buf_get_lines(feed.buf, feed:row_of(id) + 1, feed:row_of(id) + 2, false)[1] end
  for _, how in ipairs({ "opened", "closed" }) do
    vim.api.nvim_win_set_cursor(0, { feed:row_of("1r") + 1, 0 })
    feed:toggle()
    check(line("1a") == "## Part", "a tool's result " .. how .. ", the reply after it is still found: " .. line("1a"))
  end
  put({ type = "update", items = { { id = "1a", kind = "assistant", text = "done" } } })
  local lines = vim.api.nvim_buf_get_lines(feed.buf, 0, -1, false)
  check(vim.deep_equal(lines, { "", "> message 1", "  ● Bash  run the tests", "    ⎿ 2 lines", "", "done", "" }),
    "and the reply changing doesn't take the result's place: " .. table.concat(lines, " / "))
end

-- What was so already, and stays.
local function keeps()
  local feed, put = feed_of("keeps")
  put({ type = "reset", items = turn(1) })
  math.randomseed(7)
  for n = 2, 60 do
    local what, old = math.random(6), math.random(n - 1)
    if what <= 2 then
      put({ type = "append", items = turn(n) })
    elseif what == 3 then
      put({ type = "stream", text = "\n\n" .. RICH }, { type = "append", items = turn(n) })
    elseif what == 4 then
      put({ type = "stream_set", text = math.random(2) == 1 and "" or RICH }, { type = "append", items = turn(n) })
    elseif feed.blocks[old .. "a"] then
      put({ type = "append", items = turn(n) }, { type = "update", items = { { id = old .. "a", kind = "assistant",
        text = math.random(2) == 1 and "plain now" or "> [!TIP]\n> Hm.\n\n" .. RICH } } })
    else
      put({ type = "append", items = turn(n) })
    end
    if feed.blocks[old .. "r"] and math.random(3) == 1 then
      vim.api.nvim_set_current_win(vim.fn.win_findbuf(feed.buf)[1])
      vim.api.nvim_win_set_cursor(0, { feed:row_of(old .. "r") + 1, 0 })
      feed:toggle()
      vim.wait(80)
    end
  end
  local as_drawn = looks(feed.buf)
  Markdown.layout(feed.buf)
  local whole = looks(feed.buf)
  check(#whole > 200 and vim.deep_equal(as_drawn, whole), ("after 60 changes, tables and callouts are as if all were laid out at once: %d of %d"):format(#as_drawn, #whole))

  -- The newest question is the one to answer, and one answered isn't.
  local function ask(id, status)
    return { id = id, kind = "permission", request_id = id, name = "Bash", command = "ls", status = status }
  end
  put({ type = "append", items = { ask("p1", "pending"), ask("p2", "pending") } })
  local first = (feed:pending() or {}).item
  put({ type = "update", items = { ask("p2", "allowed") } })
  local second = (feed:pending() or {}).item
  put({ type = "update", items = { ask("p1", "denied") } })
  check(first.id == "p2" and second.id == "p1" and feed:pending() == nil, "what waits on you is the newest not answered")

  -- Lines from titand, cut anywhere on their way.
  local sock = vim.fn.tempname()
  local server = vim.uv.new_pipe(false)
  assert(server:bind(sock))
  local text = ("é✓ long "):rep(40000)
  local sent = vim.json.encode({ type = "spaces", spaces = { { name = text } } }) .. "\n"
    .. "not json\n" .. vim.json.encode({ type = "sessions", sessions = { { key = "a" } } }) .. "\n"
  server:listen(1, function()
    local client = vim.uv.new_pipe(false)
    server:accept(client)
    for i = 1, #sent, 7777 do client:write(sent:sub(i, i + 7776)) end
  end)
  titan.config.socket = sock
  C.sessions = {}
  titan.connect()
  vim.wait(8000, function() return #C.sessions == 1 end)
  check(#C.spaces == 1 and C.spaces[1].name == text and C.sessions[1].key == "a", "a line that comes in pieces is read whole, and one that isn't JSON is passed over")
end

-- A feed already open draws at the frame_ms of the latest setup().
local function frame()
  local feed = feed_of("frame")
  titan.setup({ frame_ms = 300 })
  local defer, waited = vim.defer_fn, nil
  vim.defer_fn = function(f, ms) waited = ms; return defer(f, 0) end
  feed.last_flush = vim.uv.hrtime()
  feed:receive({ type = "stream", text = "x" })
  vim.defer_fn = defer
  titan.setup({ frame_ms = 16 })
  check(waited and waited > 200, "an open feed takes frame_ms from a later setup(): waited " .. tostring(waited) .. " ms")
end

local parts = { { "layout", layout }, { "mddog", mddog }, { "stats", stats }, { "open", open }, { "frame", frame }, { "keeps", keeps } }


local only = arg[1]
for _, part in ipairs(parts) do
  if not only or only == part[1] then
    part[2]()
  end
end
if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
os.exit(0)
