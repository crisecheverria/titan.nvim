-- mddog's : and i, handed back to Neovim.

local State = require("titan.state")
local V = require("titan.view.base")

-- $MDD_HANDOFF for an mddog pane: the command mddog runs, with the key as
-- $1, for : and i. It hands them to V.handoff here, for session `key`
-- (nil: the window Neovim is in). Nil when this Neovim has no server.
function V.handoff_cmd(key)
  local server = vim.v.servername
  if not server or server == "" then
    return nil
  end
  -- $1 is : or i, safe between single quotes.
  local call = ("v:lua.require'titan.view'.handoff(%s, '$1')"):format(key and ("'" .. key .. "'") or "v:null")
  return ("'%s' --server '%s' --remote-expr \"%s\" >/dev/null 2>&1"):format(vim.v.progpath, server, call)
end

-- A key pressed in mddog, handed back: Rex's focus on Neovim, in the
-- session's prompt (or the window Neovim is in), and then `:` opens the
-- command line, `i` types in the prompt.
function V.handoff(key, k)
  vim.schedule(function()
    local feed = key and State.feeds[key] or nil
    local win = feed and vim.fn.win_findbuf(feed.prompt)[1] or vim.api.nvim_get_current_win()
    vim.api.nvim_set_current_win(win)
    local block = V.block_of(vim.api.nvim_win_get_buf(win))
    if block and V.rex() then
      V.run({ V.rex(), "focus", block })
    end
    local esc = vim.keycode("<C-\\><C-n>")
    if k == ":" then
      vim.api.nvim_feedkeys(esc .. ":", "n", false)
    elseif k == "i" then
      vim.api.nvim_feedkeys(esc .. (feed and "GA" or "i"), "n", false)
    end
  end)
  return ""
end

return V
