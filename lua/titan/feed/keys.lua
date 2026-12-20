-- The keys of a feed and its prompt.

local Drop = require("titan.drop")
local F = require("titan.feed.base")

function F:keys()
  local b, p = self.buf, self.prompt
  vim.keymap.set({ "i", "n" }, "<C-s>", function()
    self:send(false)
  end, { buffer = p, desc = "Titan: send" })
  vim.keymap.set("n", "<CR>", function()
    self:send(false)
  end, { buffer = p, desc = "Titan: send" })
  vim.keymap.set({ "i", "n" }, "<M-CR>", function()
    self:send(true)
  end, { buffer = p, desc = "Titan: send after this turn" })
  vim.keymap.set({ "i", "n" }, "<M-x>", function()
    self:attach(nil)
  end, { buffer = p, desc = "Titan: drop the attached files" })
  -- A copied picture: a terminal pastes nothing for it, so <C-v> attaches
  -- it, as in Claude Code. With no picture, <C-v> does what it always does.
  -- In Neovide Cmd+V reaches Neovim (a terminal keeps it): it attaches a
  -- picture too, or pastes the clipboard's text, as a paste.
  local function picture(otherwise)
    return function()
      local path = Drop.clipboard_image()
      if path then
        return self:attach({ path })
      end
      otherwise()
    end
  end
  vim.keymap.set({ "i", "n" }, "<C-v>", picture(function()
    vim.api.nvim_feedkeys(vim.keycode("<C-v>"), "n", false)
  end), { buffer = p, desc = "Titan: attach the copied picture" })
  vim.keymap.set({ "i", "n" }, "<D-v>", picture(function()
    vim.paste(Drop.clipboard_text(), -1)
  end), { buffer = p, desc = "Titan: attach the copied picture, or paste" })
  for _, buf in ipairs({ b, p }) do
    vim.keymap.set({ "i", "n" }, "<C-c>", function()
      self:request({ op = "interrupt" })
    end, { buffer = buf, desc = "Titan: interrupt" })
    for key, op in pairs({ ["<M-a>"] = "allow", ["<M-A>"] = "allow_always", ["<M-d>"] = "deny" }) do
      vim.keymap.set({ "i", "n" }, key, function()
        self:answer_waiting(op)
      end, { buffer = buf, desc = "Titan: " .. op .. " what waits" })
    end
    vim.keymap.set({ "i", "n" }, "<M-b>", function()
      self:to_bottom()
    end, { buffer = buf, desc = "Titan: jump to the latest" })
    vim.keymap.set({ "i", "n" }, "<M-g>", function()
      local waiting, row = self:pending()
      if not waiting then
        return vim.notify("Titan: nothing waits on you")
      end
      self:to_pending(waiting, row)
    end, { buffer = buf, desc = "Titan: go to what waits" })
  end
  vim.keymap.set("n", "<CR>", function()
    self:toggle()
  end, { buffer = b, desc = "Titan: open or close" })
  vim.keymap.set("n", "a", function()
    self:answer("allow")
  end, { buffer = b, desc = "Titan: allow, or answer a question" })
  vim.keymap.set("n", "A", function()
    self:answer("allow_always")
  end, { buffer = b, desc = "Titan: allow always" })
  vim.keymap.set("n", "d", function()
    self:answer("deny")
  end, { buffer = b, desc = "Titan: deny" })
  vim.keymap.set("n", "i", function()
    self:focus_prompt()
  end, { buffer = b, desc = "Titan: write" })
  vim.keymap.set("n", "D", function()
    self:diff()
  end, { buffer = b, desc = "Titan: the change, side by side" })
  vim.keymap.set("n", "R", function()
    self:read()
  end, { buffer = b, desc = "Titan: read the reply in the reader" })
  -- Completion in the prompt: @ the folder's files, / the slash commands.
  vim.bo[p].omnifunc = "v:lua.require'titan.feed'.omnifunc"
  vim.bo[p].completeopt = "menuone,noinsert,noselect,fuzzy"
  vim.keymap.set("i", "@", function()
    return "@" .. vim.api.nvim_replace_termcodes("<C-x><C-o>", true, false, true)
  end, { buffer = p, expr = true, desc = "Titan: mention a file" })
  vim.keymap.set("i", "/", function()
    local col = vim.api.nvim_win_get_cursor(0)[2]
    local slash = vim.api.nvim_replace_termcodes("/<C-x><C-o>", true, false, true)
    return (col == 0 and vim.api.nvim_win_get_cursor(0)[1] == 1) and slash or "/"
  end, { buffer = p, expr = true, desc = "Titan: a slash command" })
  vim.keymap.set("n", "gf", function()
    local b0 = self:block_at_cursor()
    local picture = self:picture_at_cursor()
    if picture then
      -- In the Mac's (or the desktop's) own viewer.
      vim.ui.open(picture)
    elseif b0 and b0.item.file then
      -- Made whole here, in the feed's folder (:bcd), before the other
      -- window's folder applies.
      local file = vim.fn.fnamemodify(b0.item.file, ":p")
      vim.cmd("wincmd p | edit " .. vim.fn.fnameescape(file))
    else
      vim.cmd("normal! gF")
    end
  end, { buffer = b, desc = "Titan: open the file" })
end

return F
