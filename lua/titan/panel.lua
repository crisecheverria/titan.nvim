-- A small buffer of rows with keys of its own (the inbox, the workers, the
-- MCP servers, a Space's board), in a window at the bottom.

local P = {}
P.__index = P

-- `name`: the buffer's (titan://inbox); `keys`: lhs -> what it does. q
-- closes every panel.
function P.new(name, filetype, keys)
  return setmetatable({ name = name, filetype = filetype, keys = keys }, P)
end

function P:valid()
  return self.buf ~= nil and vim.api.nvim_buf_is_valid(self.buf)
end

-- Whether a window shows it.
function P:shown()
  return self:valid() and #vim.fn.win_findbuf(self.buf) > 0
end

-- Shows it, made when it isn't there, in a split `size` lines tall (nil:
-- half the window). A window already showing it is left as it is.
function P:show(size)
  if not self:valid() then
    local buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_name(buf, self.name)
    vim.bo[buf].bufhidden = "hide"
    vim.bo[buf].filetype = self.filetype
    for lhs, act in pairs(self.keys) do
      vim.keymap.set("n", lhs, act, { buffer = buf, nowait = true })
    end
    vim.keymap.set("n", "q", "<cmd>close<cr>", { buffer = buf, nowait = true })
    self.buf = buf
  end
  if not self:shown() then
    vim.cmd(("botright %ssplit"):format(size or ""))
    vim.api.nvim_win_set_buf(0, self.buf)
  end
end

-- `lines` in a panel's buffer `buf`, when it is still there, from row `from`
-- to the end (0, the usual: all of it; -1: after what it has).
function P.write(buf, lines, from)
  if not buf or not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  vim.bo[buf].modifiable = true
  vim.api.nvim_buf_set_lines(buf, from or 0, -1, false, lines)
  vim.bo[buf].modifiable = false
end

function P:fill(lines)
  P.write(self.buf, lines)
end

-- The row under the cursor, from 1.
function P.row()
  return vim.api.nvim_win_get_cursor(0)[1]
end

return P
