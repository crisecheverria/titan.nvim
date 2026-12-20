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

local Config = require("titan.config")
local Draw = require("titan.markdown.draw")

local M = {}

M.FILETYPE = "titan"

-- Titan's own style, when no Markdown plugin draws the feed; false: only
-- Neovim's highlighting.
M.style = true

-- Titan's style even when a Markdown plugin is loaded, which then leaves
-- the feed alone (setup's `markdown = "titan"`).
M.own = false

Config.apply(function(config)
  M.style = config.markdown ~= false
  M.own = config.markdown == "titan"
end)

-- For checks.
M._shown, M.table_border = Draw._shown, Draw.table_border

local ns = vim.api.nvim_create_namespace("titan_markdown")
local feeds = {} -- buf -> true, the feeds to draw
local regions_of = {} -- buf -> its Markdown, as M.regions was last told
local laid = {} -- buf -> true, its tables and callouts are all laid out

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
    on_lines = function(_, _, _, first, last, new_last)
      if not feeds[buf] then
        return true
      end
      M._relayout(buf, first, last, new_last)
    end,
  })
  M._relayout(buf)
  vim.api.nvim_create_autocmd("BufWipeout", {
    buffer = buf,
    once = true,
    callback = function()
      feeds[buf], regions_of[buf], laid[buf] = nil, nil, nil
    end,
  })
end

-- What of the buffer is Markdown: rows { from, to } (`to` not included),
-- in order, each parsed on its own. `tail`: the last one, which alone moves
-- while a reply arrives; given the same `spans` table as last time, only the
-- tail is worked out again. Neovim before regions: all of it.
function M.regions(buf, spans, tail)
  local ok, parser = pcall(vim.treesitter.get_parser, buf, "markdown")
  if not ok or not parser or type(parser.set_included_regions) ~= "function" then
    return
  end
  local count = vim.api.nvim_buf_line_count(buf)
  local function add(regions, s)
    local from, to = math.max(s[1], 0), math.min(s[2], count)
    if to > from then
      local a = vim.api.nvim_buf_get_offset(buf, from)
      local b = vim.api.nvim_buf_get_offset(buf, to)
      regions[#regions + 1] = { { from, 0, a, to, 0, b } }
    end
  end
  if not spans.regions then
    spans.regions = {}
    for _, s in ipairs(spans) do
      add(spans.regions, s)
    end
  end
  local regions = vim.list_slice(spans.regions)
  add(regions, tail)
  if #regions > 0 then
    pcall(parser.set_included_regions, parser, regions)
    regions_of[buf] = regions
  end
end

-- Titan's style ---------------------------------------------------------------

-- A query of `lang`, read when it is first needed; nil when this Neovim's
-- parser doesn't have what it names.
local function query(lang, text)
  local q
  return function()
    if q == nil then
      local ok, read = pcall(vim.treesitter.query.parse, lang, text)
      q = ok and read or false
    end
    return q or nil
  end
end

local blocks_query = query("markdown", [[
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

local inline_query = query("markdown_inline", "(code_span) @inline_code")

-- What changes the lines' layout (text put inside a line, lines added
-- between them), which Neovim draws only from marks kept on the buffer:
-- tables and callouts, redrawn when the buffer changes.
local layout_query = query("markdown", [[
  (pipe_table) @table
  (block_quote) @callout_mark
  (fenced_code_block (fenced_code_block_delimiter) @fence)
]])

local layout_ns = vim.api.nvim_create_namespace("titan_markdown_layout")

-- Draws what `q` finds in `tree` on the rows `top` to `bot`.
local function draw_tree(q, tree, buf, top, bot, win)
  local root = tree:root()
  local first, _, last = root:range()
  if last < top or first > bot then
    return
  end
  for id, node in q:iter_captures(root, buf, top, bot + 1) do
    local draw = Draw.captures[q.captures[id]]
    if draw then
      draw(buf, node, top, bot, win)
    end
  end
end

local function draw_win(win, buf, top, bot)
  local q = blocks_query()
  if not q then
    return
  end
  local ok, parser = pcall(vim.treesitter.get_parser, buf, "markdown")
  if not ok or not parser then
    return
  end
  pcall(parser.parse, parser, { top, bot + 1 })
  Draw.start(ns, true)
  local iq = inline_query()
  local inline = iq and parser:children().markdown_inline
  if inline then
    for _, tree in pairs(inline:trees()) do
      draw_tree(iq, tree, buf, top, bot, win)
    end
  end
  for _, tree in pairs(parser:trees()) do
    draw_tree(q, tree, buf, top, bot, win)
  end
end

-- The pieces of Markdown the rows `from` to `to` touch, parsed: each with
-- its first row and the row after its last. By a parser of its own that
-- leaves out what is inside the text (code's languages, bold): the buffer's
-- then holds only the pieces that were on screen, which it looks through
-- at every redraw.
local function pieces(buf, from, to, count)
  local parser = vim.treesitter.languagetree.new(buf, "markdown", { injections = { markdown = "" } })
  local touched = {}
  if regions_of[buf] then
    for _, region in ipairs(regions_of[buf]) do
      if region[1][1] < to and region[1][4] > from then
        touched[#touched + 1] = region
      end
    end
    if #touched == 0 then
      return touched
    end
    parser:set_included_regions(touched)
  end
  parser:parse(true)
  local out = {}
  for i, tree in pairs(parser:trees()) do
    local region = touched[i] and touched[i][1]
    out[#out + 1] = { tree = tree, top = region and region[1] or 0, bot = region and region[4] or count }
  end
  return out
end

-- Tables and callouts, kept on the buffer: drawn again a moment after it
-- changes. `from` and `to`: the rows that changed (`to` not included);
-- without them, all of it. Every piece of Markdown they touch is drawn
-- again whole, and the others are left as they are.
function M.layout(buf, from, to)
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  if not feeds[buf] or not M.style or M.plugin_draws(buf) then
    laid[buf] = nil
    return vim.api.nvim_buf_clear_namespace(buf, layout_ns, 0, -1)
  end
  local count = vim.api.nvim_buf_line_count(buf)
  if not laid[buf] or not from then
    from, to = 0, count
  end
  from, to = math.max(from, 0), math.min(to, count)
  -- (Marks can be past the last row, too.)
  vim.api.nvim_buf_clear_namespace(buf, layout_ns, from, to < count and to or -1)
  local q = layout_query()
  if not q then
    return
  end
  Draw.start(layout_ns, false)
  local done, err = pcall(function()
    local changed = pieces(buf, from, to, count)
    for _, piece in ipairs(changed) do
      vim.api.nvim_buf_clear_namespace(buf, layout_ns, piece.top, piece.bot)
    end
    for _, piece in ipairs(changed) do
      draw_tree(q, piece.tree, buf, piece.top, piece.bot)
    end
  end)
  laid[buf] = done or nil
  if not done and vim.g.titan_debug then
    vim.notify("titan markdown: " .. tostring(err), vim.log.levels.WARN)
  end
end

local pending = {} -- buf -> the rows changed, a layout of them on its way

-- Rows `first` to `last` became `first` to `new_last` (neither end
-- included); without them, all of the buffer.
local function relayout(buf, first, last, new_last)
  first, last, new_last = first or 0, last or 0, new_last or vim.api.nvim_buf_line_count(buf)
  -- The marks of rows taken out end up on the row after: it too.
  last, new_last = last + 1, new_last + 1
  local rows = pending[buf]
  if rows then
    if rows.to >= last then
      rows.to = rows.to + new_last - last
    end
    rows.from, rows.to = math.min(rows.from, first), math.max(rows.to, new_last)
    return
  end
  pending[buf] = { from = first, to = new_last }
  vim.defer_fn(function()
    rows = pending[buf]
    pending[buf] = nil
    M.layout(buf, rows.from, rows.to)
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
