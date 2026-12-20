-- The feed's buffer: a block of lines for each item, and the reply arriving
-- as a tail after the last one. A block's first line is held by an extmark,
-- so it is redrawn in place when its item changes.

local Items = require("titan.feed.items")
local Markdown = require("titan.markdown")
local F = require("titan.feed.base")

-- The feed's own rows' colours.
local paint_ns = vim.api.nvim_create_namespace("titan_paint")

-- The colour of line `i` of an item's block, one that is Titan's own.
local function row_color(item, i, line)
  local k = item.kind
  if k == "thinking" then
    return "TitanThinking"
  elseif k == "tool_result" then
    return (i == 1 and item.is_error) and "TitanError" or "TitanMuted"
  elseif k == "permission" then
    if item.status ~= "pending" then
      return "TitanMuted"
    end
    if vim.startswith(line, "  ⚠") or vim.startswith(line, "  ?") then
      return "TitanAsk"
    end
    if vim.startswith(line, "    a allow") or vim.startswith(line, "      a answer") then
      return "TitanMuted"
    end
    return nil
  elseif k == "blocked" then
    return "TitanError"
  elseif k == "trust" then
    return "TitanAsk"
  end
  return "TitanMuted"
end

-- Colours a block's own rows, those of `lines` outside `md`, from `row`.
function F:paint(row, item, lines, md)
  for i, line in ipairs(lines) do
    local inside = md and i - 1 >= md[1] and i - 1 < md[2]
    local color = line ~= "" and not inside and row_color(item, i, line)
    if color then
      vim.api.nvim_buf_set_extmark(self.buf, paint_ns, row + i - 1, 0, { end_col = #line, hl_group = color })
      if item.kind == "tool" and i == 1 and item.name then
        local at = line:find(item.name, 1, true)
        if at then
          vim.api.nvim_buf_set_extmark(self.buf, paint_ns, row, at - 1, { end_col = at - 1 + #item.name, hl_group = "TitanTool", priority = 4097 })
        end
      end
    end
  end
end

-- Tells the parser which rows are Markdown: each block's, and the reply
-- arriving. Blocks move only when one is added, redrawn or reset, so their
-- rows are looked up again only then.
function F:mark_markdown()
  if self.md_dirty or not self.md_spans then
    local spans = {}
    for id, b in pairs(self.blocks) do
      if b.md then
        local r = self:row_of(id)
        spans[#spans + 1] = { r + b.md[1], r + b.md[2] }
      end
    end
    table.sort(spans, function(x, y)
      return x[1] < y[1]
    end)
    self.md_spans, self.md_dirty = spans, false
  end
  Markdown.regions(self.buf, self.md_spans, { self:tail_row(), vim.api.nvim_buf_line_count(self.buf) })
end

function F:set_lines(a, b, lines)
  vim.bo[self.buf].modifiable = true
  vim.api.nvim_buf_set_lines(self.buf, a, b, false, lines)
  vim.bo[self.buf].modifiable = false
end

function F:row_of(id)
  return vim.api.nvim_buf_get_extmark_by_id(self.buf, F.ns, self.blocks[id].mark, {})[1]
end

function F:tail_row()
  return vim.api.nvim_buf_get_extmark_by_id(self.buf, F.ns, self.tail, {})[1]
end

-- Keeps which blocks have pictures and which wait on the person, so nobody
-- looks through them all for those.
function F:note(id)
  local b = self.blocks[id]
  self.pic_blocks[id] = (b.pics and #b.pics > 0) or nil
  self.asks[id] = (b.item.kind == "permission" and b.item.status == "pending") or nil
end

function F:append(items)
  local at = self:tail_row()
  local lines, starts = {}, {}
  for _, item in ipairs(items) do
    if item.parent == nil then -- a subagent's own items aren't the conversation's
      if item.kind == "assistant" then
        self.last_reply = item.text
      end
      local r, pics, md = Items.render(item, false)
      starts[#starts + 1] = { item = item, offset = #lines, n = #r, pics = pics, md = md, lines = r }
      vim.list_extend(lines, r)
    end
  end
  if #lines == 0 then
    return
  end
  self:set_lines(at, at, lines)
  for _, s in ipairs(starts) do
    local mark = vim.api.nvim_buf_set_extmark(self.buf, F.ns, at + s.offset, 0, { right_gravity = false })
    self.blocks[s.item.id] = { item = s.item, mark = mark, n = s.n, open = false, pics = s.pics, md = s.md }
    self.by_mark[mark] = s.item.id
    self:note(s.item.id)
    self:paint(at + s.offset, s.item, s.lines, s.md)
  end
  vim.api.nvim_buf_set_extmark(self.buf, F.ns, at + #lines, 0, { id = self.tail, right_gravity = false })
  self.md_dirty = true
end

function F:redraw(id)
  local b = self.blocks[id]
  local row = self:row_of(id)
  local lines, pics, md = Items.render(b.item, b.open)
  vim.api.nvim_buf_clear_namespace(self.buf, paint_ns, row, row + b.n)
  -- New lines here would pull the mark of what comes next up onto this
  -- block: it is put back after them.
  local under = { row + b.n, 0 }
  local next_mark = vim.api.nvim_buf_get_extmarks(self.buf, F.ns, under, under, {})[1]
  self:set_lines(row, row + b.n, lines)
  if next_mark then
    vim.api.nvim_buf_set_extmark(self.buf, F.ns, row + #lines, 0, { id = next_mark[1], right_gravity = false })
  end
  b.n = #lines
  b.pics = pics
  b.md = md
  self.md_dirty = true
  self:paint(row, b.item, lines, md)
  self:note(id)
  vim.api.nvim_buf_set_extmark(self.buf, F.ns, row, 0, { id = b.mark, right_gravity = false })
end

function F:update(items)
  for _, item in ipairs(items) do
    local b = self.blocks[item.id]
    if b then
      b.item = item
      if item.kind == "assistant" and item.parent == nil then
        self.last_reply = item.text
      end
      self:redraw(item.id)
    end
  end
end

function F:reset(items)
  vim.api.nvim_buf_clear_namespace(self.buf, F.ns, 0, -1)
  vim.api.nvim_buf_clear_namespace(self.buf, paint_ns, 0, -1)
  self:set_lines(0, -1, { "" })
  self.blocks, self.by_mark = {}, {}
  self.pic_blocks, self.asks = {}, {}
  self.md_dirty = true
  self.tail = vim.api.nvim_buf_set_extmark(self.buf, F.ns, 0, 0, { right_gravity = false })
  self:append(items)
end

function F:stream_set(text)
  local at = self:tail_row()
  self:set_lines(at, -1, text == "" and { "" } or vim.list_extend({ "" }, Items.split(text)))
end

-- Neovim 0.13 takes the text as one string, faster than splitting it into
-- lines first; older ones say no once, and get the lines from then on.
local takes_text = nil

function F:stream_add(text)
  local last = vim.api.nvim_buf_line_count(self.buf) - 1
  local col = #vim.api.nvim_buf_get_lines(self.buf, last, last + 1, false)[1]
  vim.bo[self.buf].modifiable = true
  if takes_text ~= false then
    takes_text = pcall(vim.api.nvim_buf_set_text, self.buf, last, col, last, col, text)
  end
  if not takes_text then
    vim.api.nvim_buf_set_text(self.buf, last, col, last, col, Items.split(text))
  end
  vim.bo[self.buf].modifiable = false
end

function F:block_at_cursor()
  local row = vim.api.nvim_win_get_cursor(0)[1] - 1
  local marks = vim.api.nvim_buf_get_extmarks(self.buf, F.ns, { row, 0 }, 0, { limit = 8 })
  for _, m in ipairs(marks) do
    local id = self.by_mark[m[1]]
    if id then
      return self.blocks[id], id, m[2]
    end
  end
end

function F:toggle()
  local b, id, row = self:block_at_cursor()
  if b and (b.item.kind == "tool_result" or b.item.kind == "thinking") then
    b.open = not b.open
    self:redraw(id)
    self:mark_markdown()
    vim.api.nvim_win_set_cursor(0, { row + 1, 0 })
    self:place_pictures()
  end
end

return F
