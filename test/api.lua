-- What people's configs and fingers rely on: require("titan")'s functions,
-- setup()'s options and their defaults, :Titan's subcommands, and the keys.
-- A name missing here breaks someone. Headless, without titand.
-- nvim --headless -u NONE -l test/api.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local titan = require("titan")
local failed = 0
-- `is` has exactly the words of `want`.
local function same(is, want, what)
  want = vim.split(vim.trim(want), "%s+")
  table.sort(is)
  table.sort(want)
  local off = {}
  for _, w in ipairs(want) do
    if not vim.tbl_contains(is, w) then off[#off + 1] = "lost " .. w end
  end
  for _, w in ipairs(is) do
    if not vim.tbl_contains(want, w) then off[#off + 1] = "new " .. w end
  end
  print((#off == 0 and "ok   " or "FAIL ") .. what .. (#off > 0 and (": " .. table.concat(off, ", ")) or ""))
  if #off > 0 then failed = failed + 1 end
end

local functions = {}
for name, value in pairs(titan) do
  if type(value) == "function" then functions[#functions + 1] = name end
end
local want = [[
  _reader_whole _state board build close connect continue_shared counts
  delete_space end_session export follow_open go_space inbox inbox_refresh
  last_space mcp mcp_draw mcp_refresh neorex new new_space next next_space note open
  open_space pick prev_space read rename restart revive set setup side spaces
  stats statusline tabline_spaces tools workers workers_draw workflows
  workflows_refresh
]]
same(functions, want, "require(\"titan\")'s functions")

-- The options' defaults, as name=value.
local options = {}
for name, value in pairs(titan.config) do
  options[#options + 1] = name .. "=" .. (type(value) == "table" and "{}" or type(value) == "function" and "f()" or tostring(value))
end
want = [[
  ask=f() auto_diff=true cmd={} drops=true follow_folder=true frame_ms=16
  markdown=true neorex=true notify=true pictures=12 progress=true prompt_height=6 prompt_share=0.25 reader=mdd rex_status=true side=right
  side_width=0.4 space_keys=false space_notes=false space_tabs=true space_title=true tools=true
  view=mddog
]]
same(options, want, "setup()'s options and their defaults")

titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
C.request = function() end

local subs = vim.fn.getcompletion("Titan ", "cmdline")
want = [[
  antigravity board browse build close commands continue copy effort end export inbox mcp mistral mode model
  new next note read rename restart share side space spaces stats tools workers
  workflows
]]
same(subs, want, ":Titan's subcommands")
same(vim.fn.getcompletion("Titan space ", "cmdline"), "delete last new next prev", "and :Titan space's")

-- The Space keys: none unless space_keys = true, and gone again after.
local function space_keys()
  local out = {}
  for _, mode in ipairs({ "n", "i", "t" }) do
    for _, lhs in ipairs({ "<C-1>", "<C-9>", "<C-,>", "<C-.>", "<C-`>" }) do
      if vim.fn.maparg(lhs, mode) ~= "" then out[#out + 1] = mode .. ":" .. lhs end
    end
  end
  return #out > 0 and out or { "none" }
end
same(space_keys(), "none", "no Space keys by default")
titan.setup({ space_keys = true })
same(space_keys(), [[
  n:<C-1> n:<C-9> n:<C-,> n:<C-.> n:<C-`> i:<C-1> i:<C-9> i:<C-,> i:<C-.> i:<C-`>
  t:<C-1> t:<C-9> t:<C-,> t:<C-.> t:<C-`>
]], "space_keys = true sets them")
titan.setup({ space_keys = false })
same(space_keys(), "none", "and a later setup() without them takes them away")

-- A buffer's keys, as mode:lhs.
local function keys(buf)
  local out = {}
  for _, mode in ipairs({ "n", "i" }) do
    for _, map in ipairs(vim.api.nvim_buf_get_keymap(buf, mode)) do
      out[#out + 1] = mode .. ":" .. map.lhs
    end
  end
  return out
end
titan.open("abc")
vim.cmd("stopinsert")
local feed = C.feeds.abc
same(keys(feed.buf), [[
  n:<CR> n:a n:A n:d n:i n:D n:R n:gf n:<C-C> n:<M-a> n:<M-A> n:<M-d> n:<M-b>
  n:<M-g> i:<C-C> i:<M-a> i:<M-A> i:<M-d> i:<M-b> i:<M-g>
]], "the feed's keys")
same(keys(feed.prompt), [[
  n:<CR> n:<C-S> n:<M-CR> n:<M-x> n:<C-V> n:<D-v> n:<C-C> n:<M-a> n:<M-A>
  n:<M-d> n:<M-b> n:<M-g> i:<C-S> i:<M-CR> i:<M-x> i:<C-V> i:<D-v> i:<C-C>
  i:<M-a> i:<M-A> i:<M-d> i:<M-b> i:<M-g> i:@ i:/
]], "the prompt's")
same({ vim.bo[feed.prompt].omnifunc }, "v:lua.require'titan.feed'.omnifunc", "its completion")

local function panel(open, name, want_keys)
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(feed.prompt)[1])
  open()
  local buf = vim.api.nvim_get_current_buf()
  same({ vim.api.nvim_buf_get_name(buf):match("^titan://%w+") or "?", vim.bo[buf].filetype }, name, name)
  same(keys(buf), want_keys, "its keys")
  vim.cmd("close")
end
panel(titan.inbox, "titan://inbox titaninbox", "n:<CR> n:a n:A n:d n:c n:r n:q n:1 n:2 n:3 n:4 n:5 n:6 n:7 n:8 n:9")
panel(titan.workers, "titan://workers titanworkers", "n:<CR> n:x n:q")
panel(titan.mcp, "titan://mcp titanmcp", "n:<CR> n:s n:r n:q")
panel(titan.workflows, "titan://workflows titanworkflows", "n:<CR> n:r n:q")
want = "n:r n:o n:q"
panel(function() titan.board("sp1") end, "titan://board titanboard", want)

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
