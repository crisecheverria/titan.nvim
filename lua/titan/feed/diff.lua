-- A change Claude asks to make, the whole file before and after, side by
-- side in a tab of its own; under neorex, which has one tab page, in two
-- panes beside the feed.

local Config = require("titan.config")
local Items = require("titan.feed.items")
local F = require("titan.feed.base")

-- Whether the change's view is still open: its tab, or under neorex its
-- panes.
local function diff_open(view)
  if not view then
    return false
  end
  if view.wins then
    for _, w in ipairs(view.wins) do
      if vim.api.nvim_win_is_valid(w) then
        return true
      end
    end
    return false
  end
  return vim.api.nvim_tabpage_is_valid(view.tab)
end

-- Shows the change of block `b`, or of the one under the cursor. If anything
-- fails on the way (an autocmd of the person's config, say), the half-made
-- tab goes and the error is said once, so a session that waits on an edit
-- never leaves empty tabs behind.
function F:diff(b)
  local before = {}
  for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
    before[tab] = true
  end
  local ok, err = pcall(self.show_diff, self, b)
  if not ok then
    if self.diff_view and self.diff_view.wins then
      self:close_diff()
    end
    self.diff_view = nil
    for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
      if not before[tab] and #vim.api.nvim_list_tabpages() > 1 then
        pcall(vim.cmd.tabclose, vim.api.nvim_tabpage_get_number(tab))
      end
    end
    local why = tostring(err):gsub("\nstack traceback:.*", "")
    vim.notify("Titan: couldn't show the change: " .. why, vim.log.levels.ERROR)
  end
end

-- While the request waits, a, A and d answer it there and close the tab.
function F:show_diff(b)
  b = b or self:block_at_cursor()
  local item = b and b.item
  if not item or not Items.diffable(item) then
    return vim.notify("Titan: no change here to show")
  end
  local view = self.diff_view
  if view and view.block == b and diff_open(view) then
    if view.wins then
      for _, w in ipairs(view.wins) do
        if vim.api.nvim_win_is_valid(w) then
          return vim.api.nvim_set_current_win(w)
        end
      end
    end
    return vim.api.nvim_set_current_tabpage(view.tab)
  end
  self:close_diff()
  local before = vim.fn.filereadable(item.path) == 1 and table.concat(vim.fn.readfile(item.path, "b"), "\n") or ""
  local after
  if item.content then
    after = item.content
  else
    local at = before:find(item.old, 1, true)
    if not at then
      -- The file moved on since: show the two strings alone.
      before, after = item.old, item.new
    elseif item.replace_all then
      after = table.concat(vim.split(before, item.old, { plain = true }), item.new)
    else
      after = before:sub(1, at - 1) .. item.new .. before:sub(at + #item.old)
    end
  end
  local ft = vim.filetype.match({ filename = item.path }) or ""
  local waits = item.status == "pending"
  local keys = waits and "a allow · A always · d deny · q close" or "q close"
  local where = vim.fn.fnamemodify(item.path, ":~:."):gsub("%%", "%%%%")
  local panes = Config.neorex()
  if panes then
    -- neorex: each window is a Rex pane, and there is one tab page.
    vim.cmd("botright vnew")
    self.diff_view = { wins = { vim.api.nvim_get_current_win() }, block = b }
  else
    vim.cmd("tabnew")
    self.diff_view = { tab = vim.api.nvim_get_current_tabpage(), block = b }
  end
  local function side(text, name)
    local buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, vim.split(text, "\n", { plain = true }))
    pcall(vim.api.nvim_buf_set_name, buf, ("titan://%s/%s (%s)"):format(self.key, vim.fn.fnamemodify(item.path, ":t"), name))
    vim.bo[buf].filetype = ft
    vim.bo[buf].modifiable = false
    vim.bo[buf].bufhidden = "wipe"
    vim.keymap.set("n", "q", function()
      self:close_diff()
    end, { buffer = buf, nowait = true, desc = "Titan: close the change" })
    if waits then
      for key, op in pairs({ a = "allow", A = "allow_always", d = "deny" }) do
        vim.keymap.set("n", key, function()
          self:answer_block(b, op)
          self:close_diff()
          self:focus_prompt()
        end, { buffer = buf, nowait = true, desc = "Titan: " .. op .. " the change" })
      end
    end
    vim.api.nvim_win_set_buf(0, buf)
    vim.wo.winbar = ("%s · %s · %s"):format(name == "now" and "NOW" or "AFTER", where, keys)
    vim.cmd("diffthis")
  end
  side(before, "now")
  vim.cmd("rightbelow vsplit")
  if panes then
    table.insert(self.diff_view.wins, vim.api.nvim_get_current_win())
  end
  side(after, "after")
end

-- Closes the change's tab, if it is open.
function F:close_diff()
  local view = self.diff_view
  self.diff_view = nil
  if view and view.wins then
    for _, w in ipairs(view.wins) do
      if vim.api.nvim_win_is_valid(w) and #vim.api.nvim_list_wins() > 1 then
        pcall(vim.api.nvim_win_close, w, true)
      end
    end
  elseif view and vim.api.nvim_tabpage_is_valid(view.tab) and #vim.api.nvim_list_tabpages() > 1 then
    vim.cmd("tabclose " .. vim.api.nvim_tabpage_get_number(view.tab))
  end
end

-- An edit Claude asks to make opens side by side by itself, once, while
-- this feed is on screen; the tab closes when the request is answered.
function F:follow_diff()
  local view = self.diff_view
  if view and view.block.item.status ~= "pending" then
    vim.schedule(function()
      if self.diff_view == view then
        self:close_diff()
      end
    end)
  end
  if not Config.values.auto_diff or #vim.fn.win_findbuf(self.buf) == 0 then
    return
  end
  local waiting = self:pending()
  if not waiting or not Items.diffable(waiting.item) then
    return
  end
  self.diffed = self.diffed or {}
  local id = waiting.item.request_id
  if self.diffed[id] then
    return
  end
  self.diffed[id] = true
  vim.schedule(function()
    if waiting.item.status == "pending" then
      vim.cmd("stopinsert")
      self:diff(waiting)
    end
  end)
end

return F
