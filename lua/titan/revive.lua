-- After :restart or a session file, windows come back holding empty buffers
-- named titan://…, which only this plugin can fill. Put each session's feed
-- and prompt back where they were; close Titan's other views (the inbox, a
-- change); drop the names of the rest. Sessions themselves live in titand,
-- so nothing of theirs was lost.

local State = require("titan.state")

return function()
  local live = {}
  for _, f in pairs(State.feeds) do
    live[f.buf], live[f.prompt] = true, true
  end
  local feeds, dead = {}, {}
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    local name = vim.api.nvim_buf_get_name(buf)
    if not live[buf] and name:find("^titan://") then
      local key, rest = name:match("^titan://(%x+)/(.*)$")
      -- Free the name for the real feed.
      pcall(vim.api.nvim_buf_set_name, buf, ("titan-restored://%d"):format(buf))
      dead[#dead + 1] = buf
      local wins = vim.fn.win_findbuf(buf)
      if key and rest == "prompt" then
        vim.b[buf].titan_prompt = key
      elseif key and not rest:find(" %(") and #wins > 0 then
        vim.b[buf].titan_feed = key
        feeds[#feeds + 1] = { key = key, win = wins[1] }
      else
        for _, w in ipairs(wins) do
          if #vim.api.nvim_tabpage_list_wins(vim.api.nvim_win_get_tabpage(w)) > 1 then
            pcall(vim.api.nvim_win_close, w, true)
          end
        end
      end
    end
  end
  local back = vim.api.nvim_get_current_win()
  for _, f in ipairs(feeds) do
    if vim.api.nvim_win_is_valid(f.win) then
      vim.api.nvim_set_current_win(f.win)
      require("titan.sessions").open(f.key)
    end
  end
  if vim.api.nvim_win_is_valid(back) and #feeds == 0 then
    vim.api.nvim_set_current_win(back)
  end
  -- What wasn't filled (a prompt with no feed above it) goes.
  for _, buf in ipairs(dead) do
    if vim.api.nvim_buf_is_valid(buf) then
      for _, w in ipairs(vim.fn.win_findbuf(buf)) do
        if #vim.api.nvim_tabpage_list_wins(vim.api.nvim_win_get_tabpage(w)) > 1 then
          pcall(vim.api.nvim_win_close, w, true)
        end
      end
      if #vim.fn.win_findbuf(buf) == 0 then
        pcall(vim.api.nvim_buf_delete, buf, { force = true })
      end
    end
  end
end
