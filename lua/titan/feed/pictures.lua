-- A feed's pictures: drawn on the rows kept for them while those are in view.

local Pictures = require("titan.pictures")
local F = require("titan.feed.base")

-- Each picture of this feed wholly in view in a window of this tab, drawn
-- on its blank rows; the others hidden.
function F:place_pictures()
  local owner = "feed:" .. self.key .. ":"
  if not next(self.pic_blocks) then
    if self.had_pictures then
      self.had_pictures = false
      Pictures.show(owner, {})
    end
    return
  end
  if not Pictures.can_draw() then
    return
  end
  self.had_pictures = true
  local want = {}
  if vim.api.nvim_buf_is_valid(self.buf) then
    local tab = vim.api.nvim_get_current_tabpage()
    for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
      if vim.api.nvim_win_get_tabpage(win) == tab then
        local top, bottom = vim.fn.line("w0", win), vim.fn.line("w$", win)
        local width = vim.api.nvim_win_get_width(win)
        for id in pairs(self.pic_blocks) do
          local b = self.blocks[id]
          local row = b and self:row_of(id)
          for k, pic in ipairs(b and b.pics or {}) do
            local first = row + pic.offset + 1
            if pic.rows > 0 and first >= top and first + pic.rows - 1 <= bottom then
              local pos = vim.fn.screenpos(win, first, 1)
              if pos.row > 0 then
                want[owner .. win .. ":" .. id .. ":" .. k] = { path = pic.path, opts = Pictures.place(pic.path, pos.row, pos.col, width) }
              end
            end
          end
        end
      end
    end
  end
  Pictures.show(owner, want)
end

-- The picture under the cursor, or the block's first.
function F:picture_at_cursor()
  local b, _, row = self:block_at_cursor()
  if not b or not b.pics or #b.pics == 0 then
    return nil
  end
  local here = vim.api.nvim_win_get_cursor(0)[1] - 1 - row
  local pick = b.pics[1]
  for _, pic in ipairs(b.pics) do
    if pic.label <= here then
      pick = pic
    end
  end
  return pick.path
end

return F
