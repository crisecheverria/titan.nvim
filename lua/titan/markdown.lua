-- Markdown in the feed. Only what is Markdown is read as Markdown: your
-- messages, Claude's replies and an open tool result. The feed's own rows
-- (● a tool, ⎿ its result, ✻ thinking, ⚠ a question) are Titan's, coloured
-- by the feed, so no Markdown plugin takes them for a list, a quote or a
-- code block.
--
-- The feed's filetype is "titan", read by Neovim's markdown parser, each
-- block on its own. render-markdown.nvim draws it when it is loaded (the
-- feed joins its file_types); else Titan's own style does: headings with a
-- band, code on a shaded ground, bullets, quote bars and rules. Neovim's
-- own highlighting hides ** and ` and the code fences either way.

local M = {}

M.FILETYPE = "titan"

-- Titan's own style, when no Markdown plugin draws the feed; false: only
-- Neovim's highlighting.
M.style = true

local ns = vim.api.nvim_create_namespace("titan_markdown")
local feeds = {} -- buf -> true, the feeds to draw

local function link(name, to)
  vim.api.nvim_set_hl(0, name, { link = to, default = true })
end

local function colors()
  link("TitanH1Bg", "DiffAdd")
  link("TitanH2Bg", "DiffChange")
  link("TitanCode", "ColorColumn")
  link("TitanBullet", "@markup.list")
  link("TitanQuote", "@markup.quote")
  link("TitanRule", "LineNr")
  -- The feed's own rows.
  link("TitanTool", "Function")
  link("TitanMuted", "Comment")
  link("TitanThinking", "Comment")
  link("TitanAsk", "DiagnosticWarn")
  link("TitanError", "DiagnosticError")
end
colors()
vim.api.nvim_create_autocmd("ColorScheme", {
  group = vim.api.nvim_create_augroup("titan_markdown", { clear = true }),
  callback = colors,
})

-- render-markdown.nvim's state, when it is loaded.
local function render_markdown()
  if not package.loaded["render-markdown"] then
    return nil
  end
  local ok, state = pcall(require, "render-markdown.state")
  if ok and type(state) == "table" and type(state.file_types) == "table" then
    return state
  end
end

-- Whether a Markdown plugin draws this buffer, so Titan's style stays off.
function M.plugin_draws(buf)
  if not render_markdown() then
    return false
  end
  local ok, manager = pcall(require, "render-markdown.core.manager")
  return ok and type(manager.attached) == "function" and manager.attached(buf) == true
end

-- A new feed buffer: its filetype, read as Markdown, and drawn. Before
-- the filetype is set, so render-markdown attaches on its FileType.
function M.setup_buf(buf)
  pcall(vim.treesitter.language.register, "markdown", M.FILETYPE)
  local state = render_markdown()
  if state and not vim.tbl_contains(state.file_types, M.FILETYPE) then
    table.insert(state.file_types, M.FILETYPE)
  end
  vim.bo[buf].filetype = M.FILETYPE
  pcall(vim.treesitter.start, buf, "markdown")
  feeds[buf] = true
  vim.api.nvim_create_autocmd("BufWipeout", {
    buffer = buf,
    once = true,
    callback = function()
      feeds[buf] = nil
    end,
  })
end

-- What of the buffer is Markdown: rows { from, to } (`to` not included),
-- in order, each parsed on its own. Neovim before regions: all of it.
function M.regions(buf, spans)
  local ok, parser = pcall(vim.treesitter.get_parser, buf, "markdown")
  if not ok or not parser or type(parser.set_included_regions) ~= "function" then
    return
  end
  local regions = {}
  local count = vim.api.nvim_buf_line_count(buf)
  for _, s in ipairs(spans) do
    local from, to = math.max(s[1], 0), math.min(s[2], count)
    if to > from then
      local a = vim.api.nvim_buf_get_offset(buf, from)
      local b = vim.api.nvim_buf_get_offset(buf, to)
      regions[#regions + 1] = { { from, 0, a, to, 0, b } }
    end
  end
  if #regions > 0 then
    pcall(parser.set_included_regions, parser, regions)
  end
end

-- Titan's style ---------------------------------------------------------------

local query
local function get_query()
  if query == nil then
    local ok, q = pcall(vim.treesitter.query.parse, "markdown", [[
      (atx_heading) @heading
      (fenced_code_block) @code
      [(list_marker_minus) (list_marker_plus) (list_marker_star)] @bullet
      (block_quote_marker) @quote
      (block_quote (block_continuation) @quote)
      (block_quote (paragraph (inline (block_continuation) @quote)))
      (thematic_break) @rule
    ]])
    query = ok and q or false
  end
  return query
end

local function mark(buf, row, col, opts)
  opts.ephemeral = true
  pcall(vim.api.nvim_buf_set_extmark, buf, ns, row, col, opts)
end

local draw = {}

function draw.heading(buf, node, top, bot)
  local row = node:range()
  if row < top or row > bot then
    return
  end
  local marker = node:child(0)
  if not marker then
    return
  end
  local level = tonumber(marker:type():match("^atx_h(%d)_marker$") or "")
  if not level then
    return
  end
  local _, mcol, _, ecol = marker:range()
  local line = vim.api.nvim_buf_get_lines(buf, row, row + 1, false)[1] or ""
  if line:sub(ecol + 1, ecol + 1) == " " then
    ecol = ecol + 1
  end
  mark(buf, row, mcol, { end_col = ecol, conceal = "" })
  if level <= 2 then
    mark(buf, row, 0, { line_hl_group = "TitanH" .. level .. "Bg" })
  end
end

function draw.code(buf, node, top, bot)
  local srow, _, erow, ecol = node:range()
  if ecol == 0 then
    erow = erow - 1
  end
  for row = math.max(srow, top), math.min(erow, bot) do
    mark(buf, row, 0, { line_hl_group = "TitanCode" })
  end
end

function draw.bullet(buf, node, top, bot)
  local row, col = node:range()
  if row >= top and row <= bot then
    mark(buf, row, col, { virt_text = { { "•", "TitanBullet" } }, virt_text_pos = "overlay" })
  end
end

function draw.quote(buf, node, top, bot)
  local row, col, _, ecol = node:range()
  if row < top or row > bot then
    return
  end
  local text = vim.api.nvim_buf_get_text(buf, row, col, row, ecol, {})[1] or ""
  local at = text:find(">", 1, true)
  if at then
    mark(buf, row, col + at - 1, { virt_text = { { "▍", "TitanQuote" } }, virt_text_pos = "overlay" })
  end
end

function draw.rule(buf, node, top, bot, win)
  local row = node:range()
  if row >= top and row <= bot then
    local width = vim.api.nvim_win_get_width(win)
    mark(buf, row, 0, { virt_text = { { ("─"):rep(width), "TitanRule" } }, virt_text_pos = "overlay" })
  end
end

local function draw_win(win, buf, top, bot)
  local q = get_query()
  if not q then
    return
  end
  local ok, parser = pcall(vim.treesitter.get_parser, buf, "markdown")
  if not ok or not parser then
    return
  end
  pcall(parser.parse, parser, { top, bot + 1 })
  for _, tree in pairs(parser:trees()) do
    local root = tree:root()
    local rs, _, re = root:range()
    if re >= top and rs <= bot then
      for id, node in q:iter_captures(root, buf, top, bot + 1) do
        local f = draw[q.captures[id]]
        if f then
          f(buf, node, top, bot, win)
        end
      end
    end
  end
end

vim.api.nvim_set_decoration_provider(ns, {
  on_win = function(_, win, buf, top, bot)
    if feeds[buf] and M.style and not M.plugin_draws(buf) then
      local ok, err = pcall(draw_win, win, buf, top, bot)
      if not ok and vim.g.titan_debug then
        vim.notify("titan markdown: " .. tostring(err), vim.log.levels.WARN)
      end
    end
    return false
  end,
})

return M
