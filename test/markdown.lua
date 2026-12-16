-- Titan's own Markdown style, headless: tables, callouts and the rest.
-- nvim --headless -u NONE -l test/markdown.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local M = require("titan.markdown")
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

local buf = vim.api.nvim_create_buf(false, true)
vim.api.nvim_buf_set_lines(buf, 0, -1, false, {
  "| Name | Role |",
  "|---|---|",
  "| Benji | **companion** |",
  "| Rex |",
  "",
  "> [!WARNING]",
  "> Careful.",
  "",
  "> [!nonsense]",
  "> Just a quote.",
  "",
  "```lua",
  "a = 1",
  "```",
})
M.setup_buf(buf)
M.layout(buf)
local layout = vim.api.nvim_get_namespaces().titan_markdown_layout
local marks = vim.api.nvim_buf_get_extmarks(buf, layout, 0, -1, { details = true })
local function on(row)
  return vim.tbl_filter(function(m) return m[2] == row end, marks)
end
local function texts(row, key)
  local out = {}
  for _, m in ipairs(on(row)) do
    for _, chunk in ipairs(m[4][key] or {}) do
      out[#out + 1] = chunk[1]
    end
  end
  return table.concat(out)
end
local function lines(row)
  local out = {}
  for _, m in ipairs(on(row)) do
    for _, l in ipairs(m[4].virt_lines or {}) do
      out[#out + 1] = table.concat(vim.tbl_map(function(c) return c[1] end, l))
    end
  end
  return out
end

check(M._shown("**a** `b` [c](d)") == 5, "a cell's width leaves its markup out")
check(M.table_border({ 2, 3 }, "┌", "┬", "┐") == "┌──┬───┐", "a border fits the columns")
-- Widths: Name 7 (" Benji "), Role 11 (" companion ", its ** hidden).
check(vim.deep_equal(lines(0), { "┌───────┬───────────┐" }), "a top border above the table: " .. vim.inspect(lines(0)))
check(vim.deep_equal(lines(3), { "└───────┴───────────┘" }), "and one under it: " .. vim.inspect(lines(3)))
check(texts(1, "virt_text") == "├───────┼───────────┤", "the line under the header: " .. texts(1, "virt_text"))
check(texts(0, "virt_text") == (" "):rep(1 + 5), "the header's cells pad to their columns: '" .. texts(0, "virt_text") .. "'")
check(texts(3, "virt_text") == "  " .. (" "):rep(11) .. "│", "a short row gets its missing cell: '" .. texts(3, "virt_text") .. "'")
local pipes = vim.tbl_filter(function(m) return m[4].conceal == "│" end, on(2))
check(#pipes == 3, "each pipe shows as a line: " .. #pipes)
check(texts(5, "virt_text") == "⚠ Warning", "a callout shows its mark: " .. texts(5, "virt_text"))
check(#on(8) == 0, "an unknown one stays a quote")
local function hides(row)
  return #vim.tbl_filter(function(m) return m[4].conceal_lines ~= nil end, on(row)) == 1
end
check(hides(11) and hides(13) and not hides(12), "a code block's fence lines are hidden")

-- Changed text is laid out again.
vim.api.nvim_buf_set_lines(buf, 5, 6, false, { "> [!TIP]" })
vim.wait(500, function()
  marks = vim.api.nvim_buf_get_extmarks(buf, layout, 0, -1, { details = true })
  return texts(5, "virt_text") == "✓ Tip"
end)
check(texts(5, "virt_text") == "✓ Tip", "an edit lays it out again: " .. texts(5, "virt_text"))

-- Off: no marks kept.
M.style = false
M.layout(buf)
check(#vim.api.nvim_buf_get_extmarks(buf, layout, 0, -1, {}) == 0, "with Titan's style off nothing is kept")
M.style = true

-- render-markdown.nvim loaded: it draws the feed, unless markdown = "titan".
package.loaded["render-markdown"] = {}
package.loaded["render-markdown.state"] = { file_types = { "markdown" } }
package.loaded["render-markdown.core.manager"] = { attached = function() return true end }
M.layout(buf)
check(M.plugin_draws(buf) and #vim.api.nvim_buf_get_extmarks(buf, layout, 0, -1, {}) == 0, "with render-markdown loaded, it draws the feed")
M.own = true
M.layout(buf)
check(not M.plugin_draws(buf) and #vim.api.nvim_buf_get_extmarks(buf, layout, 0, -1, {}) > 0, "with markdown = \"titan\", Titan does")
local other = vim.api.nvim_create_buf(false, true)
M.setup_buf(other)
check(not vim.tbl_contains(package.loaded["render-markdown.state"].file_types, "titan"), "and the feed isn't given to render-markdown")
M.own = false

-- Under neorex, view = "feed" keeps the feed in Neovim instead of mddog.
local View, Reader = require("titan.view"), require("titan.reader")
local exe_was, rex_was, block_was = Reader.exe, View.rex, vim.env.REX_BLOCK
package.loaded.titan = { neorex = function() return true end, config = { view = "mddog" } }
Reader.exe = function() return "mdd" end
View.rex = function() return "rex" end
vim.env.REX_BLOCK, vim.g.neorex = "block:test", true
check(View.on(), "under neorex, a session shows in mddog")
package.loaded.titan.config.view = "feed"
check(not View.on(), "with view = \"feed\", in the feed")
package.loaded.titan, Reader.exe, View.rex, vim.env.REX_BLOCK, vim.g.neorex = nil, exe_was, rex_was, block_was, nil

-- R under neorex: the whole conversation in mddog's view, the reply under
-- the cursor with view = "feed".
local Titan = require("titan")
local config_was = Titan.config
Titan.config = vim.tbl_extend("force", config_was, { view = "mddog", reader_whole = nil })
vim.g.neorex = true
check(Titan._reader_whole(), "under neorex, R reads the whole conversation")
Titan.config.view = "feed"
check(not Titan._reader_whole(), "with view = \"feed\", the reply under the cursor")
Titan.config, vim.g.neorex = config_was, nil

-- mddog's : and i, handed back: in the session's prompt, : the command
-- line, i typing at its end.
do
  local fed = {}
  local feed_was = vim.api.nvim_feedkeys
  vim.api.nvim_feedkeys = function(keys) fed[#fed + 1] = keys end
  local prompt = vim.api.nvim_create_buf(false, true)
  local pwin = vim.api.nvim_open_win(prompt, false, { split = "below" })
  package.loaded.titan = { _state = function() return { feeds = { s1 = { prompt = prompt } } } end }
  local rex_was = View.rex
  View.rex = function() return nil end
  View.handoff("s1", ":")
  vim.wait(200, function() return #fed > 0 end)
  check(vim.api.nvim_get_current_win() == pwin and fed[1] == vim.keycode("<C-\\><C-n>:"), "mddog's : opens Neovim's command line, in the session's prompt")
  View.handoff("s1", "i")
  vim.wait(200, function() return #fed > 1 end)
  check(fed[2] == vim.keycode("<C-\\><C-n>GA"), "and i types at the prompt's end")
  vim.api.nvim_feedkeys, View.rex, package.loaded.titan = feed_was, rex_was, nil
  vim.api.nvim_win_close(pwin, true)
  check(View.handoff_cmd("s1") == nil or View.handoff_cmd("s1"):find("handoff('s1', '$1')", 1, true) ~= nil, "mddog is told how to hand them back: " .. tostring(View.handoff_cmd("s1")))
end

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
