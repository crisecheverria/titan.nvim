-- Jumping to the latest: <M-b>, and a small button at the foot of a feed
-- scrolled up past its last line.

local View = require("titan.view")
local F = require("titan.feed.base")

vim.api.nvim_set_hl(0, "TitanJump", { default = true, link = "PmenuSel" })
local JUMP = " ↓ Latest · <M-b> "

-- Every window of this feed goes to its last line, which it then follows.
function F:to_bottom()
  local last = vim.api.nvim_buf_line_count(self.buf)
  for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
    vim.api.nvim_win_set_cursor(win, { last, 0 })
    vim.api.nvim_win_call(win, function()
      vim.cmd("normal! zb")
    end)
  end
  self:jump_button()
  -- Under neorex the conversation is in mddog: that pane to its end too.
  View.to_end(self.key)
end

-- A small button at the foot of each window of this feed that doesn't show
-- its last line: <M-b>, or a click on it, jumps there. It goes once the
-- last line is in view.
function F:jump_button()
  self.jumps = self.jumps or {}
  local wanted = {}
  if vim.api.nvim_buf_is_valid(self.buf) then
    local last = vim.api.nvim_buf_line_count(self.buf)
    for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
      if vim.fn.line("w$", win) < last then
        wanted[win] = true
      end
    end
  end
  for win, float in pairs(self.jumps) do
    if not wanted[win] or not vim.api.nvim_win_is_valid(win) or not vim.api.nvim_win_is_valid(float) then
      pcall(vim.api.nvim_win_close, float, true)
      self.jumps[win] = nil
    end
  end
  for win in pairs(wanted) do
    local width = vim.fn.strdisplaywidth(JUMP)
    local config = {
      relative = "win",
      win = win,
      anchor = "SE",
      row = vim.api.nvim_win_get_height(win),
      col = math.floor((vim.api.nvim_win_get_width(win) + width) / 2),
      width = width,
      height = 1,
      style = "minimal",
      focusable = true,
      zindex = 50,
      noautocmd = true,
    }
    local float = self.jumps[win]
    if float then
      config.noautocmd = nil
      vim.api.nvim_win_set_config(float, config)
    else
      local buf = vim.api.nvim_create_buf(false, true)
      vim.api.nvim_buf_set_lines(buf, 0, -1, false, { JUMP })
      vim.bo[buf].bufhidden = "wipe"
      float = vim.api.nvim_open_win(buf, false, config)
      vim.wo[float].winhighlight = "Normal:TitanJump"
      vim.b[buf].titan_jump = true
      -- A click on it lands in it: jump, and go back where you were.
      vim.api.nvim_create_autocmd("WinEnter", {
        buffer = buf,
        callback = function()
          vim.schedule(function()
            local back = vim.fn.win_getid(vim.fn.winnr("#"))
            self:to_bottom()
            local prompt = vim.fn.win_findbuf(self.prompt)[1]
            if vim.api.nvim_win_is_valid(back) and not vim.b[vim.api.nvim_win_get_buf(back)].titan_jump then
              vim.api.nvim_set_current_win(back)
            elseif prompt then
              vim.api.nvim_set_current_win(prompt)
            end
          end)
        end,
      })
      self.jumps[win] = float
    end
  end
end

return F
