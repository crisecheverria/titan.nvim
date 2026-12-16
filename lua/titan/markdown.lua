-- Markdown in the feed. Only what is Markdown is read as Markdown: your
-- messages, Claude's replies and an open tool result. The feed's own rows
-- (● a tool, ⎿ its result, ✻ thinking, ⚠ a question) are Titan's, coloured
-- by the feed, so no Markdown plugin takes them for a list, a quote or a
-- code block.
--
-- The feed's filetype is "titan", read by Neovim's markdown parser, each
-- block on its own. render-markdown.nvim draws it when it is loaded (the
-- feed joins its file_types); else Titan's own style does: bold headings,
-- the first two with a band; code on a shaded ground with its language;
-- inline code shaded; tables with borders and their columns lined up;
-- checkboxes; callouts (> [!NOTE]) with their mark and colour; bullets,
-- quote bars and rules. Neovim's own highlighting hides ** and `, the code
-- fences and a link's address either way. All of it is text, so it works
-- in any terminal.

local M = {}

M.FILETYPE = "titan"

-- Titan's own style, when no Markdown plugin draws the feed; false: only
-- Neovim's highlighting.
M.style = true

-- Titan's style even when a Markdown plugin is loaded, which then leaves
-- the feed alone (setup's `markdown = "titan"`).
M.own = false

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
  vim.api.nvim_set_hl(0, "TitanHeading", { bold = true, default = true })
  link("TitanCodeLang", "Comment")
  link("TitanInlineCode", "ColorColumn")
  link("TitanTableBorder", "LineNr")
  link("TitanUnchecked", "@markup.list.unchecked")
  link("TitanChecked", "@markup.list.checked")
  link("TitanNote", "DiagnosticInfo")
  link("TitanTip", "DiagnosticOk")
  link("TitanImportant", "DiagnosticHint")
  link("TitanWarning", "DiagnosticWarn")
  link("TitanCaution", "DiagnosticError")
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
  if M.own or not package.loaded["render-markdown"] then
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
  vim.api.nvim_buf_attach(buf, false, {
    on_lines = function()
      if not feeds[buf] then
        return true
      end
      M._relayout(buf)
    end,
  })
  M._relayout(buf)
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
      (task_list_marker_unchecked) @unchecked
      (task_list_marker_checked) @checked
      (fenced_code_block (info_string) @lang)
    ]])
    query = ok and q or false
  end
  return query
end

-- What changes the lines' layout (text put inside a line, lines added
-- between them), which Neovim draws only from marks kept on the buffer:
-- tables and callouts, redrawn when the buffer changes.
local layout_query
local function get_layout_query()
  if layout_query == nil then
    local ok, q = pcall(vim.treesitter.query.parse, "markdown", [[
      (pipe_table) @table
      (block_quote) @callout_mark
      (fenced_code_block (fenced_code_block_delimiter) @fence)
    ]])
    layout_query = ok and q or false
  end
  return layout_query
end

local inline_query
local function get_inline_query()
  if inline_query == nil then
    local ok, q = pcall(vim.treesitter.query.parse, "markdown_inline", "(code_span) @inline_code")
    inline_query = ok and q or false
  end
  return inline_query
end

local layout_ns = vim.api.nvim_create_namespace("titan_markdown_layout")
local laying_out = false -- marks are kept, in layout_ns

local function mark(buf, row, col, opts)
  if laying_out then
    pcall(vim.api.nvim_buf_set_extmark, buf, layout_ns, row, col, opts)
  else
    opts.ephemeral = true
    pcall(vim.api.nvim_buf_set_extmark, buf, ns, row, col, opts)
  end
end

local draw = {}

-- A whole row on a ground of its own, under the text's colours. (Neovim
-- draws no line_hl_group from marks kept for one redraw.)
local function band(buf, row, hl)
  mark(buf, row, 0, { end_row = row + 1, end_col = 0, hl_group = hl, hl_eol = true, priority = 50, strict = false })
end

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
  mark(buf, row, ecol, { end_row = row + 1, end_col = 0, hl_group = "TitanHeading", strict = false })
  if level <= 2 then
    band(buf, row, "TitanH" .. level .. "Bg")
  end
end

function draw.code(buf, node, top, bot)
  local srow, _, erow, ecol = node:range()
  if ecol == 0 then
    erow = erow - 1
  end
  for row = math.max(srow, top), math.min(erow, bot) do
    band(buf, row, "TitanCode")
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
    local _, hl = M.callout_of(buf, node)
    mark(buf, row, col + at - 1, { virt_text = { { "▍", hl or "TitanQuote" } }, virt_text_pos = "overlay" })
  end
end

-- Callouts, GitHub's: > [!NOTE] and the like, by their mark.
M.CALLOUTS = {
  NOTE = { "✎ Note", "TitanNote" },
  TIP = { "✓ Tip", "TitanTip" },
  IMPORTANT = { "! Important", "TitanImportant" },
  WARNING = { "⚠ Warning", "TitanWarning" },
  CAUTION = { "✕ Caution", "TitanCaution" },
}

-- The callout a node is in, if any: its kind, colour and the row of its
-- mark, with the mark's columns.
function M.callout_of(buf, node)
  while node and node:type() ~= "block_quote" do
    node = node:parent()
  end
  if not node then
    return
  end
  local row = node:range()
  local line = vim.api.nvim_buf_get_lines(buf, row, row + 1, false)[1] or ""
  local from, kind, to = line:match("^%s*>%s*()%[!(%a+)%]()")
  local c = kind and M.CALLOUTS[kind:upper()]
  if c then
    return kind:upper(), c[2], row, from - 1, to - 1
  end
end

local callouts_drawn = {} -- row -> true, this layout

function draw.callout_mark(buf, node, top, bot)
  local kind, hl, row, from, to = M.callout_of(buf, node)
  if not kind or row < top or row > bot or callouts_drawn[row] then
    return
  end
  callouts_drawn[row] = true
  mark(buf, row, from, { end_col = to, conceal = "" })
  mark(buf, row, from, { virt_text = { { M.CALLOUTS[kind][1], hl } }, virt_text_pos = "inline" })
end

-- A code block's fence lines, hidden. Neovim's own highlighting hides
-- them too, unless render-markdown.nvim was loaded: it turns that off for
-- every Markdown buffer, the feed's too.
function draw.fence(buf, node, top, bot)
  local row = node:range()
  if row >= top and row <= bot then
    mark(buf, row, 0, { conceal_lines = "" })
  end
end

function draw.unchecked(buf, node, top, bot)
  local row, col, _, ecol = node:range()
  if row >= top and row <= bot then
    mark(buf, row, col, { end_col = ecol, conceal = "☐", hl_group = "TitanUnchecked" })
  end
end

function draw.checked(buf, node, top, bot)
  local row, col, _, ecol = node:range()
  if row >= top and row <= bot then
    mark(buf, row, col, { end_col = ecol, conceal = "☑", hl_group = "TitanChecked" })
  end
end

-- A code block's language, at the right of its first line (its fence
-- line is hidden).
function draw.lang(buf, node, top, bot)
  local row = node:range() + 1
  if row >= top and row <= bot then
    local lang = vim.treesitter.get_node_text(node, buf):match("^%s*([^%s{]+)")
    if lang then
      mark(buf, row, 0, { virt_text = { { lang .. " ", "TitanCodeLang" } }, virt_text_pos = "right_align" })
    end
  end
end

function draw.inline_code(buf, node, top, bot)
  local row, col, erow, ecol = node:range()
  if row >= top and row <= bot then
    mark(buf, row, col, { end_row = erow, end_col = ecol, hl_group = "TitanInlineCode" })
  end
end

-- Tables ----------------------------------------------------------------------

-- A table row's pipes: their byte columns, outside code and escapes.
local function pipes_of(line)
  local out, code, i = {}, false, 1
  while i <= #line do
    local ch = line:sub(i, i)
    if ch == "\\" and not code then
      i = i + 1
    elseif ch == "`" then
      code = not code
    elseif ch == "|" and not code then
      out[#out + 1] = i - 1
    end
    i = i + 1
  end
  return out
end

-- How wide a cell shows, its markup hidden.
local function shown(text)
  text = text:gsub("!?%[([^%]]*)%]%b()", "%1"):gsub("`", ""):gsub("%*", ""):gsub("__", ""):gsub("\\(.)", "%1")
  return vim.fn.strdisplaywidth(text)
end
M._shown = shown

-- A row's cells: { from, to, width }, `to` the column of the pipe after it
-- or the line's end.
local function cells_of(line)
  local pipes = pipes_of(line)
  local first = line:find("%S") or 1
  local cells = {}
  local start = 0
  local i = 1
  if pipes[1] and pipes[1] == first - 1 then
    start, i = pipes[1] + 1, 2
  else
    start = first - 1
  end
  for k = i, #pipes do
    cells[#cells + 1] = { start, pipes[k] }
    start = pipes[k] + 1
  end
  local rest = line:sub(start + 1)
  if rest:find("%S") then
    local stop = #line - #rest:match("%s*$")
    cells[#cells + 1] = { start, stop }
  end
  for _, c in ipairs(cells) do
    c[3] = shown(line:sub(c[1] + 1, c[2]))
  end
  return cells, pipes
end

-- A table's top and bottom borders and the line under its header, for
-- these column widths.
function M.table_border(widths, left, mid, right)
  local parts = {}
  for k, w in ipairs(widths) do
    parts[k] = ("─"):rep(w)
  end
  return left .. table.concat(parts, mid) .. right
end

function draw.table(buf, node, top, bot)
  local srow, _, erow, ecol = node:range()
  if ecol == 0 then
    erow = erow - 1
  end
  if erow < top or srow > bot then
    return
  end
  local lines = vim.api.nvim_buf_get_lines(buf, srow, erow + 1, false)
  local rows, widths = {}, {}
  for i, line in ipairs(lines) do
    local cells, pipes = cells_of(line)
    rows[i] = { cells = cells, pipes = pipes }
    for k, c in ipairs(cells) do
      widths[k] = math.max(widths[k] or 1, c[3])
    end
  end
  if #widths == 0 then
    return
  end
  local indent = (lines[1]:match("^%s*") or "")
  local pad = { indent, "Normal" }
  if srow >= top then
    mark(buf, srow, 0, {
      virt_lines = { { pad, { M.table_border(widths, "┌", "┬", "┐"), "TitanTableBorder" } } },
      virt_lines_above = true,
    })
  end
  if erow <= bot then
    mark(buf, erow, 0, { virt_lines = { { pad, { M.table_border(widths, "└", "┴", "┘"), "TitanTableBorder" } } } })
  end
  for i, r in ipairs(rows) do
    local row = srow + i - 1
    if row >= top and row <= bot then
      local line = lines[i]
      if i == 2 and line:match("^[%s|:%-]+$") then
        mark(buf, row, #indent, {
          virt_text = { { M.table_border(widths, "├", "┼", "┤"), "TitanTableBorder" } },
          virt_text_pos = "overlay",
        })
      else
        local lead = r.pipes[1] ~= nil and r.pipes[1] == #indent
        if not lead then
          mark(buf, row, #indent, { virt_text = { { "│", "TitanTableBorder" } }, virt_text_pos = "inline" })
        end
        for _, p in ipairs(r.pipes) do
          mark(buf, row, p, { end_col = p + 1, conceal = "│", hl_group = "TitanTableBorder" })
        end
        for k, c in ipairs(r.cells) do
          local more = widths[k] - c[3]
          if more > 0 then
            mark(buf, row, c[2], { virt_text = { { (" "):rep(more), "Normal" } }, virt_text_pos = "inline" })
          end
        end
        local last = r.cells[#r.cells]
        local tail = {}
        if last and last[2] >= #line then
          tail[#tail + 1] = { "│", "TitanTableBorder" }
        end
        for k = #r.cells + 1, #widths do
          tail[#tail + 1] = { (" "):rep(widths[k]), "Normal" }
          tail[#tail + 1] = { "│", "TitanTableBorder" }
        end
        if #tail > 0 then
          mark(buf, row, #line, { virt_text = tail, virt_text_pos = "inline" })
        end
      end
    end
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
  local iq = get_inline_query()
  local inline = iq and parser:children().markdown_inline
  if inline then
    for _, tree in pairs(inline:trees()) do
      local root = tree:root()
      local rs, _, re = root:range()
      if re >= top and rs <= bot then
        for id, node in iq:iter_captures(root, buf, top, bot + 1) do
          local f = draw[iq.captures[id]]
          if f then
            f(buf, node, top, bot, win)
          end
        end
      end
    end
  end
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

-- Tables and callouts, kept on the buffer: drawn again a moment after it
-- changes.
function M.layout(buf)
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  vim.api.nvim_buf_clear_namespace(buf, layout_ns, 0, -1)
  if not feeds[buf] or not M.style or M.plugin_draws(buf) then
    return
  end
  local q = get_layout_query()
  local ok, parser = pcall(vim.treesitter.get_parser, buf, "markdown")
  if not q or not ok or not parser then
    return
  end
  pcall(parser.parse, parser, true)
  laying_out, callouts_drawn = true, {}
  local bot = vim.api.nvim_buf_line_count(buf)
  local done, err = pcall(function()
    for _, tree in pairs(parser:trees()) do
      for id, node in q:iter_captures(tree:root(), buf, 0, bot) do
        local f = draw[q.captures[id]]
        if f then
          f(buf, node, 0, bot)
        end
      end
    end
  end)
  laying_out = false
  if not done and vim.g.titan_debug then
    vim.notify("titan markdown: " .. tostring(err), vim.log.levels.WARN)
  end
end

local pending = {} -- buf -> true, a layout on its way
local function relayout(buf)
  if pending[buf] then
    return
  end
  pending[buf] = true
  vim.defer_fn(function()
    pending[buf] = nil
    M.layout(buf)
  end, 30)
end
M._relayout = relayout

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
