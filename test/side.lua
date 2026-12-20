-- :Titan side: the column it opens, its width, moving it, closing it.
-- Headless, without titand.
-- nvim --headless -u NONE -l test/side.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
vim.o.columns, vim.o.lines = 200, 50
local titan = require("titan")
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
C.request = function() end
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

-- The tab's windows, left to right then top to bottom, as "x:what".
local function layout()
  local out = {}
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local buf = vim.api.nvim_win_get_buf(win)
    local what = vim.b[buf].titan_feed and "feed" or vim.b[buf].titan_prompt and "prompt" or "code"
    local pos = vim.api.nvim_win_get_position(win)
    out[#out + 1] = { pos[2], pos[1], what, win }
  end
  table.sort(out, function(a, b)
    if a[1] ~= b[1] then return a[1] < b[1] end
    return a[2] < b[2]
  end)
  return out
end
local function names()
  return table.concat(vim.tbl_map(function(w) return (w[1] == 0 and "L:" or "R:") .. w[3] end, layout()), " ")
end

-- A session opened once (so the column has one to show), then only a file
-- being edited in view.
titan.open("abc")
vim.cmd("stopinsert")
vim.cmd("only")
vim.cmd("edit " .. vim.fn.tempname() .. ".lua")
local code = vim.api.nvim_get_current_win()
check(names() == "L:code", "starts with only the code: " .. names())

vim.cmd("Titan side")
check(names() == "L:code R:feed R:prompt", ":Titan side: feed over prompt on the right: " .. names())
local feed = C.feeds.abc
check(vim.api.nvim_get_current_buf() == feed.prompt, "the prompt has the focus")
local fwin = vim.fn.win_findbuf(feed.buf)[1]
check(vim.api.nvim_win_get_width(fwin) == 80, "40% of 200 columns wide: " .. vim.api.nvim_win_get_width(fwin))
vim.cmd("wincmd =")
check(vim.api.nvim_win_get_width(vim.fn.win_findbuf(feed.buf)[1]) == 80, "keeps its width when windows even out")
check(vim.api.nvim_win_is_valid(code), "the code's window stays")

vim.cmd("Titan side left")
check(names() == "L:feed L:prompt R:code", ":Titan side left moves it: " .. names())
check(vim.api.nvim_win_get_width(vim.fn.win_findbuf(feed.buf)[1]) == 80, "same width on the left")

vim.cmd("Titan side")
check(names() == "L:code", ":Titan side again closes it: " .. names())
check(C.feeds.abc ~= nil and vim.api.nvim_buf_is_valid(feed.buf), "the session's feed is still there")

vim.cmd("Titan side")
check(names() == "L:feed L:prompt R:code", "reopens on the side it was on: " .. names())
vim.cmd("Titan side right")
check(names() == "L:code R:feed R:prompt", "and moves back: " .. names())
vim.cmd("Titan side right")
check(names() == "L:code R:feed R:prompt", "the side it is on already: stays: " .. names())
vim.cmd("Titan side")

-- The session in the code's place (as :Titan opens it): the column takes it over.
vim.api.nvim_set_current_win(code)
titan.open("abc")
vim.cmd("stopinsert")
vim.cmd("Titan side")
local feeds = #vim.fn.win_findbuf(feed.buf)
check(feeds == 1 and names() == "L:code R:feed R:prompt", "a feed in view moves into the column: " .. names())
check(vim.api.nvim_win_is_valid(code) and vim.api.nvim_win_get_buf(code) ~= feed.buf, "its window stays, back on the file")

vim.cmd("silent! Titan side up")
check(names():match("R:feed R:prompt$") ~= nil, ":Titan side up is refused, nothing moves")
check(vim.tbl_contains(vim.fn.getcompletion("Titan side ", "cmdline"), "left"), ":Titan side completes left and right")

titan.config.side_width = 50
vim.cmd("Titan side")
vim.cmd("Titan side")
check(vim.api.nvim_win_get_width(vim.fn.win_findbuf(feed.buf)[1]) == 50, "side_width in columns: " .. vim.api.nvim_win_get_width(vim.fn.win_findbuf(feed.buf)[1]))

-- prompt_height: a prompt opened after it is set is that tall.
titan.config.prompt_height = 9
vim.cmd("Titan side")
vim.cmd("Titan side")
local pwin = vim.fn.win_findbuf(feed.prompt)[1]
check(pwin and vim.api.nvim_win_get_height(pwin) == 9, "prompt_height: the prompt opens 9 rows tall: " .. (pwin and vim.api.nvim_win_get_height(pwin) or "none"))

print(failed == 0 and "all ok" or (failed .. " failed"))
vim.cmd(failed == 0 and "qa!" or "cq!")
