-- How each piece of Markdown looks in Titan's own style: a function for each
-- capture of the queries in markdown.lua, which puts its marks on the rows
-- `top` to `bot`.

local D = {}

-- Capture name -> draws it: (buf, node, top, bot, win).
D.captures = {}

-- Where marks go: a namespace, and whether they are for one redraw alone.
local target_ns, for_redraw

-- Marks made from here on go to `ns`; `ephemeral`: for this redraw alone,
-- else kept on the buffer.
function D.start(ns, ephemeral)
  target_ns, for_redraw = ns, ephemeral
  D.callouts_drawn = {}
end

local function mark(buf, row, col, opts)
  opts.ephemeral = for_redraw or nil
  pcall(vim.api.nvim_buf_set_extmark, buf, target_ns, row, col, opts)
end

-- A whole row on a ground of its own, under the text's colours. (Neovim
-- draws no line_hl_group from marks kept for one redraw.)
local function band(buf, row, hl)
  mark(buf, row, 0, { end_row = row + 1, end_col = 0, hl_group = hl, hl_eol = true, priority = 50, strict = false })
end

function D.captures.heading(buf, node, top, bot)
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

function D.captures.code(buf, node, top, bot)
  local srow, _, erow, ecol = node:range()
  if ecol == 0 then
    erow = erow - 1
  end
  for row = math.max(srow, top), math.min(erow, bot) do
    band(buf, row, "TitanCode")
  end
end

function D.captures.bullet(buf, node, top, bot)
  local row, col = node:range()
  if row >= top and row <= bot then
    mark(buf, row, col, { virt_text = { { "•", "TitanBullet" } }, virt_text_pos = "overlay" })
  end
end

function D.captures.quote(buf, node, top, bot)
  local row, col, _, ecol = node:range()
  if row < top or row > bot then
    return
  end
  local text = vim.api.nvim_buf_get_text(buf, row, col, row, ecol, {})[1] or ""
  local at = text:find(">", 1, true)
  if at then
    local _, hl = D.callout_of(buf, node)
    mark(buf, row, col + at - 1, { virt_text = { { "▍", hl or "TitanQuote" } }, virt_text_pos = "overlay" })
  end
end

-- Callouts, GitHub's: > [!NOTE] and the like, by their mark.
D.CALLOUTS = {
  NOTE = { "✎ Note", "TitanNote" },
  TIP = { "✓ Tip", "TitanTip" },
  IMPORTANT = { "! Important", "TitanImportant" },
  WARNING = { "⚠ Warning", "TitanWarning" },
  CAUTION = { "✕ Caution", "TitanCaution" },
}

-- The callout a node is in, if any: its kind, colour and the row of its
-- mark, with the mark's columns.
function D.callout_of(buf, node)
  while node and node:type() ~= "block_quote" do
    node = node:parent()
  end
  if not node then
    return
  end
  local row = node:range()
  local line = vim.api.nvim_buf_get_lines(buf, row, row + 1, false)[1] or ""
  local from, kind, to = line:match("^%s*>%s*()%[!(%a+)%]()")
  local c = kind and D.CALLOUTS[kind:upper()]
  if c then
    return kind:upper(), c[2], row, from - 1, to - 1
  end
end

function D.captures.callout_mark(buf, node, top, bot)
  local kind, hl, row, from, to = D.callout_of(buf, node)
  if not kind or row < top or row > bot or D.callouts_drawn[row] then
    return
  end
  D.callouts_drawn[row] = true
  mark(buf, row, from, { end_col = to, conceal = "" })
  mark(buf, row, from, { virt_text = { { D.CALLOUTS[kind][1], hl } }, virt_text_pos = "inline" })
end

-- A code block's fence lines, hidden. Neovim's own highlighting hides
-- them too, unless render-markdown.nvim was loaded: it turns that off for
-- every Markdown buffer, the feed's too.
function D.captures.fence(buf, node, top, bot)
  local row = node:range()
  if row >= top and row <= bot then
    mark(buf, row, 0, { conceal_lines = "" })
  end
end

function D.captures.unchecked(buf, node, top, bot)
  local row, col, _, ecol = node:range()
  if row >= top and row <= bot then
    mark(buf, row, col, { end_col = ecol, conceal = "☐", hl_group = "TitanUnchecked" })
  end
end

function D.captures.checked(buf, node, top, bot)
  local row, col, _, ecol = node:range()
  if row >= top and row <= bot then
    mark(buf, row, col, { end_col = ecol, conceal = "☑", hl_group = "TitanChecked" })
  end
end

-- A code block's language, at the right of its first line (its fence
-- line is hidden).
function D.captures.lang(buf, node, top, bot)
  local row = node:range() + 1
  if row >= top and row <= bot then
    local lang = vim.treesitter.get_node_text(node, buf):match("^%s*([^%s{]+)")
    if lang then
      mark(buf, row, 0, { virt_text = { { lang .. " ", "TitanCodeLang" } }, virt_text_pos = "right_align" })
    end
  end
end

function D.captures.inline_code(buf, node, top, bot)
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
D._shown = shown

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
function D.table_border(widths, left, mid, right)
  local parts = {}
  for k, w in ipairs(widths) do
    parts[k] = ("─"):rep(w)
  end
  return left .. table.concat(parts, mid) .. right
end

function D.captures.table(buf, node, top, bot)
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
      virt_lines = { { pad, { D.table_border(widths, "┌", "┬", "┐"), "TitanTableBorder" } } },
      virt_lines_above = true,
    })
  end
  if erow <= bot then
    mark(buf, erow, 0, { virt_lines = { { pad, { D.table_border(widths, "└", "┴", "┘"), "TitanTableBorder" } } } })
  end
  for i, r in ipairs(rows) do
    local row = srow + i - 1
    if row >= top and row <= bot then
      local line = lines[i]
      if i == 2 and line:match("^[%s|:%-]+$") then
        mark(buf, row, #indent, {
          virt_text = { { D.table_border(widths, "├", "┼", "┤"), "TitanTableBorder" } },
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

function D.captures.rule(buf, node, top, bot, win)
  local row = node:range()
  if row >= top and row <= bot then
    local width = vim.api.nvim_win_get_width(win)
    mark(buf, row, 0, { virt_text = { { ("─"):rep(width), "TitanRule" } }, virt_text_pos = "overlay" })
  end
end

return D
