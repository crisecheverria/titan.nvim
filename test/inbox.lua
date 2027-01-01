-- The inbox's keys answer the request the cursor was put on, also when the
-- list is read again and it moved. Headless, without titand.
-- nvim --headless -u NONE -l test/inbox.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local titan = require("titan")
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

local items, sent = {}, {}
C.request = function(_, op, done)
  if op.op == "inbox" then
    return done({ type = "inbox", items = vim.deepcopy(items) })
  end
  sent[#sent + 1] = op
end
local function asks(id)
  return { word = "permission", session = "s-" .. id, request_id = id, title = id, headline = "run " .. id }
end
local function list(...)
  items = vim.tbl_map(asks, { ... })
  titan.inbox_refresh()
end
local function on(id)
  vim.api.nvim_win_set_cursor(0, { vim.fn.search("run " .. id, "nw"), 0 })
end
local function here_is(id)
  return vim.api.nvim_get_current_line():find("run " .. id, 1, true) ~= nil
end
-- What pressing `key` sent: its request's id, or nil.
local function press(key)
  sent = {}
  vim.api.nvim_feedkeys(key, "xt", false)
  return sent[1] and sent[1].request_id
end

titan.inbox()
list("one", "two", "three")
check(vim.api.nvim_win_get_cursor(0)[1] == 1 and press("a") == nil, "it opens on no request")

on("one")
list("new", "one", "two", "three")
check(here_is("one") and press("a") == "one", "one that comes in above doesn't take the cursor's place")

list("new", "one", "two", "three")
on("two")
list("three", "two", "one")
check(here_is("two") and press("d") == "two", "nor does another order")

list("one", "five", "three")
on("five")
list("one", "three")
check(press("a") == nil, "one answered elsewhere leaves the cursor on none, not on the next")

list("one", "two", "three")
on("one")
check(press("a") == "one", "one is answered here")
list("new", "two", "three")
check(here_is("two") and press("a") == "two", "then the cursor is on the one that followed it")

list("one")
on("one")
list()
vim.api.nvim_win_set_cursor(0, { 3, 0 })
list("new")
check(press("a") == nil, "nor is one that comes to an empty list under the cursor")

print(failed == 0 and "inbox: all ok" or ("inbox: " .. failed .. " failed"))
os.exit(failed == 0 and 0 or 1)
